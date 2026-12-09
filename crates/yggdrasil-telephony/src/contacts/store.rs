//! Archivio della rubrica su MongoDB. Contratti del Task 2: le impostazioni
//! sono vere, il resto delle operazioni arriva nel Task 3.

use super::csv::{ImportCounts, ImportPlan};
use super::model::{
    Contact, ContactFields, ContactMatch, ContactPage, ContactPatch, ContactsSettings,
};
use super::rules::{
    clean_fields, contact_label, fold, regex_escape, search_text, sort_key, stored_numbers,
    validate_contact,
};
use super::{
    CONTACTS_COLLECTION, CONTACTS_SETTINGS_ID, MAX_CONTACTS, MAX_DELETE_IDS, MAX_PERSONAL_CONTACTS,
    MAX_QUERY_CHARS, PAGE_SIZE, PERSONAL_CONTACTS_COLLECTION,
};
use crate::TelephonyError;
use crate::settings::SETTINGS_COLLECTION;
use futures::TryStreamExt;
use futures::future::try_join_all;
use mongodb::Database;
use mongodb::bson::oid::ObjectId;
use mongodb::bson::{DateTime, Document, doc};
use std::collections::HashMap;

/// Contatti per blocco nelle scritture in massa (spec §7.5).
const BLOCK: usize = 500;
/// Cifre minime di una parola di ricerca per cercare anche nei numeri.
const MIN_SEARCH_DIGITS: usize = 3;

/// Archivio di una collezione di contatti. `owner` è sempre `None` per la
/// rubrica condivisa; il pezzo 7 lo userà per i contatti personali.
#[derive(Clone)]
pub struct ContactStore {
    pub db: Database,
    pub collection: String,
    pub owner: Option<String>,
}

/// Una voce della directory: etichetta, campi del nome e numeri così come
/// salvati.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirectoryEntry {
    pub label: String,
    pub first_name: String,
    pub last_name: String,
    pub company: String,
    pub numbers: Vec<super::model::StoredNumber>,
}

fn invalid(message: impl Into<String>) -> TelephonyError {
    TelephonyError::InvalidValue(message.into())
}

fn to_document(contact: &Contact) -> Result<Document, TelephonyError> {
    mongodb::bson::to_document(contact).map_err(|error| invalid(error.to_string()))
}

fn to_match(contact: &Contact) -> ContactMatch {
    ContactMatch {
        id: contact.id,
        label: contact_label(&contact.fields()),
        company: contact.company.clone(),
        created_at: contact.created_at,
    }
}

/// Valida e pulisce i campi; i numeri con la stessa chiave nello stesso
/// contatto sono un errore.
fn prepare(fields: &ContactFields, country: &str) -> Result<ContactFields, TelephonyError> {
    validate_contact(fields).map_err(|error| invalid(error.message))?;
    let fields = clean_fields(fields);
    let numbers = stored_numbers(&fields.numbers, country);
    for (index, number) in numbers.iter().enumerate() {
        if numbers[..index].iter().any(|other| other.key == number.key) {
            return Err(invalid("Lo stesso numero compare due volte nel contatto"));
        }
    }
    Ok(fields)
}

/// Il documento per i `fields` puliti.
fn build(
    id: ObjectId,
    fields: &ContactFields,
    country: &str,
    by: &str,
    created_at: DateTime,
) -> Contact {
    Contact {
        id,
        first_name: fields.first_name.clone(),
        last_name: fields.last_name.clone(),
        company: fields.company.clone(),
        email: fields.email.clone(),
        notes: fields.notes.clone(),
        numbers: stored_numbers(&fields.numbers, country),
        sort_key: sort_key(fields),
        search: search_text(fields),
        created_at,
        updated_at: DateTime::now(),
        updated_by: by.to_string(),
    }
}

impl ContactStore {
    /// La rubrica condivisa del tenant.
    pub fn shared(db: &Database) -> Self {
        Self {
            db: db.clone(),
            collection: CONTACTS_COLLECTION.to_string(),
            owner: None,
        }
    }

    /// I contatti personali di `owner`: ogni filtro e ogni documento portano
    /// `owner`. È l'unico costruttore che apre `personal_contacts` con un
    /// proprietario; `owner` viene dalla sessione, mai da un input.
    pub fn personal(db: &Database, owner: &str) -> Self {
        Self {
            db: db.clone(),
            collection: PERSONAL_CONTACTS_COLLECTION.to_string(),
            owner: Some(owner.to_string()),
        }
    }

    /// I contatti in ordine `sort_key` con etichetta e numeri, fino a
    /// `limit` e filtrati da `q`, per la directory dei telefoni.
    pub async fn directory(
        &self,
        limit: u64,
        q: &str,
    ) -> Result<Vec<DirectoryEntry>, TelephonyError> {
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        let found: Vec<Contact> = self
            .contacts()
            .find(self.search_filter(q))
            .sort(doc! { "sort_key": 1, "_id": 1 })
            .limit(limit)
            .await?
            .try_collect()
            .await?;
        Ok(found
            .into_iter()
            .map(|contact| DirectoryEntry {
                label: contact_label(&contact.fields()),
                first_name: contact.first_name,
                last_name: contact.last_name,
                company: contact.company,
                numbers: contact.numbers,
            })
            .collect())
    }

    /// Contatti al massimo dell'archivio e messaggio di archivio pieno.
    pub fn capacity(&self) -> (u64, String) {
        if self.owner.is_some() {
            (
                MAX_PERSONAL_CONTACTS,
                format!("Contatti personali pieni: al massimo {MAX_PERSONAL_CONTACTS} contatti"),
            )
        } else {
            (
                MAX_CONTACTS,
                format!("Rubrica piena: al massimo {MAX_CONTACTS} contatti"),
            )
        }
    }

    fn contacts(&self) -> mongodb::Collection<Contact> {
        self.db.collection(&self.collection)
    }

    fn documents(&self) -> mongodb::Collection<Document> {
        self.db.collection(&self.collection)
    }

    /// Filtro di base: i contatti di questo archivio.
    fn base(&self) -> Document {
        match &self.owner {
            Some(owner) => doc! { "owner": owner },
            None => Document::new(),
        }
    }

    fn with_owner(&self, mut document: Document) -> Document {
        if let Some(owner) = &self.owner {
            document.insert("owner", owner.as_str());
        }
        document
    }

    /// Filtro della ricerca (spec §8.2): ogni parola compare in `search` o,
    /// con almeno 3 cifre, le sue cifre in un `numbers.digits`.
    fn search_filter(&self, q: &str) -> Document {
        let mut filter = self.base();
        let query: String = q.chars().take(MAX_QUERY_CHARS).collect();
        let mut clauses = Vec::new();
        for word in fold(&query).split(' ').filter(|w| !w.is_empty()) {
            let mut any = vec![doc! { "search": { "$regex": regex_escape(word) } }];
            let digits: String = word.chars().filter(char::is_ascii_digit).collect();
            if digits.len() >= MIN_SEARCH_DIGITS {
                any.push(doc! { "numbers.digits": { "$regex": regex_escape(&digits) } });
            }
            clauses.push(doc! { "$or": any });
        }
        if !clauses.is_empty() {
            filter.insert("$and", clauses);
        }
        filter
    }

    pub async fn list(&self, q: &str, page: u64) -> Result<ContactPage, TelephonyError> {
        let filter = self.search_filter(q);
        let total = self.contacts().count_documents(filter.clone()).await?;
        let items: Vec<Contact> = self
            .contacts()
            .find(filter)
            .sort(doc! { "sort_key": 1, "_id": 1 })
            .skip(page.saturating_mul(PAGE_SIZE))
            .limit(PAGE_SIZE as i64)
            .await?
            .try_collect()
            .await?;
        Ok(ContactPage {
            items,
            total,
            page,
            page_size: PAGE_SIZE,
        })
    }

    /// Al più `limit` contatti della ricerca dopo la chiave `after`
    /// (`sort_key`, `_id`), in ordine `sort_key` e `_id`, senza `skip`: il
    /// `bool` dice se ce ne sono altri dopo.
    pub async fn list_after(
        &self,
        q: &str,
        after: Option<(&str, ObjectId)>,
        limit: u32,
    ) -> Result<(Vec<Contact>, bool), TelephonyError> {
        let mut filter = self.search_filter(q);
        if let Some((key, id)) = after {
            filter = doc! { "$and": [
                filter,
                { "$or": [
                    { "sort_key": { "$gt": key } },
                    { "sort_key": key, "_id": { "$gt": id } },
                ] },
            ] };
        }
        let limit = limit.max(1);
        let mut items: Vec<Contact> = self
            .contacts()
            .find(filter)
            .sort(doc! { "sort_key": 1, "_id": 1 })
            .limit(i64::from(limit) + 1)
            .await?
            .try_collect()
            .await?;
        let more = items.len() > limit as usize;
        items.truncate(limit as usize);
        Ok((items, more))
    }

    /// Tutti i contatti della ricerca, in ordine (esportazione).
    pub async fn search_all(&self, q: &str) -> Result<Vec<Contact>, TelephonyError> {
        Ok(self
            .contacts()
            .find(self.search_filter(q))
            .sort(doc! { "sort_key": 1, "_id": 1 })
            .await?
            .try_collect()
            .await?)
    }

    /// Gli id di tutti i contatti (importazione).
    pub async fn all_ids(&self) -> Result<Vec<ObjectId>, TelephonyError> {
        let documents: Vec<Document> = self
            .documents()
            .find(self.base())
            .projection(doc! { "_id": 1 })
            .await?
            .try_collect()
            .await?;
        Ok(documents
            .iter()
            .filter_map(|d| d.get_object_id("_id").ok())
            .collect())
    }

    /// Campi salvati dei contatti con questi id (importazione: le colonne
    /// assenti dal file lasciano questi valori). Gli id sconosciuti mancano.
    pub async fn fields_by_ids(
        &self,
        ids: &[ObjectId],
    ) -> Result<HashMap<ObjectId, ContactFields>, TelephonyError> {
        let mut found = HashMap::with_capacity(ids.len());
        for block in ids.chunks(BLOCK) {
            let mut filter = self.base();
            filter.insert("_id", doc! { "$in": block.to_vec() });
            let contacts: Vec<Contact> = self.contacts().find(filter).await?.try_collect().await?;
            for contact in contacts {
                found.insert(contact.id, contact.fields());
            }
        }
        Ok(found)
    }

    pub async fn get(&self, id: ObjectId) -> Result<Option<Contact>, TelephonyError> {
        let mut filter = self.base();
        filter.insert("_id", id);
        Ok(self.contacts().find_one(filter).await?)
    }

    pub async fn create(
        &self,
        fields: ContactFields,
        by: &str,
        country: &str,
    ) -> Result<Contact, TelephonyError> {
        let fields = prepare(&fields, country)?;
        let (max, full) = self.capacity();
        if self.count().await? >= max {
            return Err(TelephonyError::Conflict(full));
        }
        let contact = build(ObjectId::new(), &fields, country, by, DateTime::now());
        self.documents()
            .insert_one(self.with_owner(to_document(&contact)?))
            .await?;
        Ok(contact)
    }

    pub async fn update(
        &self,
        id: ObjectId,
        patch: ContactPatch,
        by: &str,
        country: &str,
    ) -> Result<Contact, TelephonyError> {
        let existing = self
            .get(id)
            .await?
            .ok_or_else(|| TelephonyError::NotFound("contatto".to_string()))?;
        let mut fields = existing.fields();
        patch.apply(&mut fields);
        let fields = prepare(&fields, country)?;
        let contact = build(id, &fields, country, by, existing.created_at);
        let mut filter = self.base();
        filter.insert("_id", id);
        let result = self
            .documents()
            .replace_one(filter, self.with_owner(to_document(&contact)?))
            .await?;
        if result.matched_count == 0 {
            return Err(TelephonyError::NotFound("contatto".to_string()));
        }
        Ok(contact)
    }

    pub async fn delete(&self, id: ObjectId) -> Result<bool, TelephonyError> {
        let mut filter = self.base();
        filter.insert("_id", id);
        Ok(self.documents().delete_one(filter).await?.deleted_count > 0)
    }

    pub async fn delete_many(&self, ids: &[ObjectId]) -> Result<u64, TelephonyError> {
        if ids.len() > MAX_DELETE_IDS {
            return Err(invalid(format!(
                "Al massimo {MAX_DELETE_IDS} contatti per cancellazione"
            )));
        }
        let mut filter = self.base();
        filter.insert("_id", doc! { "$in": ids });
        Ok(self.documents().delete_many(filter).await?.deleted_count)
    }

    pub async fn count(&self) -> Result<u64, TelephonyError> {
        Ok(self.documents().count_documents(self.base()).await?)
    }

    async fn with_keys(
        &self,
        keys: &[String],
        except: Option<ObjectId>,
    ) -> Result<Vec<ContactMatch>, TelephonyError> {
        if keys.is_empty() {
            return Ok(Vec::new());
        }
        let mut filter = self.base();
        filter.insert("numbers.key", doc! { "$in": keys });
        if let Some(id) = except {
            filter.insert("_id", doc! { "$ne": id });
        }
        let found: Vec<Contact> = self
            .contacts()
            .find(filter)
            .sort(doc! { "created_at": 1, "_id": 1 })
            .await?
            .try_collect()
            .await?;
        Ok(found.iter().map(to_match).collect())
    }

    /// I contatti del primo numero (nell'ordine di `keys`) che ne ha, dal
    /// più vecchio (spec §6.2: la prima chiave che trova un contatto vince).
    pub async fn find_by_keys(&self, keys: &[String]) -> Result<Vec<ContactMatch>, TelephonyError> {
        for key in keys {
            let found = self.with_keys(std::slice::from_ref(key), None).await?;
            if !found.is_empty() {
                return Ok(found);
            }
        }
        Ok(Vec::new())
    }

    /// I contatti (tranne `except`) che hanno una di queste chiavi.
    pub async fn duplicates(
        &self,
        keys: &[String],
        except: Option<ObjectId>,
    ) -> Result<Vec<ContactMatch>, TelephonyError> {
        self.with_keys(keys, except).await
    }

    /// Riscrive le chiavi dei numeri di tutti i contatti per il Paese, in
    /// blocchi da 500. Restituisce quanti contatti sono cambiati.
    pub async fn rekey(&self, country: &str) -> Result<u64, TelephonyError> {
        let mut changed = 0u64;
        let mut last: Option<ObjectId> = None;
        loop {
            let mut filter = self.base();
            if let Some(id) = last {
                filter.insert("_id", doc! { "$gt": id });
            }
            let block: Vec<Contact> = self
                .contacts()
                .find(filter)
                .sort(doc! { "_id": 1 })
                .limit(BLOCK as i64)
                .await?
                .try_collect()
                .await?;
            let Some(tail) = block.last() else { break };
            last = Some(tail.id);
            let collection = self.documents();
            let mut updates = Vec::new();
            for contact in &block {
                let numbers = stored_numbers(&contact.fields().numbers, country);
                if numbers != contact.numbers {
                    let value = mongodb::bson::to_bson(&numbers)
                        .map_err(|error| invalid(error.to_string()))?;
                    updates.push(collection.update_one(
                        doc! { "_id": contact.id },
                        doc! { "$set": { "numbers": value } },
                    ));
                }
            }
            changed += updates.len() as u64;
            try_join_all(updates.into_iter().map(|update| async { update.await })).await?;
            if block.len() < BLOCK {
                break;
            }
        }
        Ok(changed)
    }

    /// Scrive il piano (spec §6.5): crea e aggiorna in blocchi, poi toglie i
    /// contatti mancanti.
    pub async fn apply_import(
        &self,
        plan: &ImportPlan,
        by: &str,
        country: &str,
    ) -> Result<ImportCounts, TelephonyError> {
        let mut counts = ImportCounts::default();
        for block in plan.create.chunks(BLOCK) {
            let documents = block
                .iter()
                .map(|fields| {
                    let fields = clean_fields(fields);
                    let contact = build(ObjectId::new(), &fields, country, by, DateTime::now());
                    Ok(self.with_owner(to_document(&contact)?))
                })
                .collect::<Result<Vec<_>, TelephonyError>>()?;
            counts.created += self
                .documents()
                .insert_many(documents)
                .await?
                .inserted_ids
                .len() as u64;
        }
        for block in plan.update.chunks(BLOCK) {
            let collection = self.documents();
            let mut updates = Vec::new();
            for (id, fields) in block {
                let fields = clean_fields(fields);
                let contact = build(*id, &fields, country, by, DateTime::now());
                let mut set = to_document(&contact)?;
                set.remove("_id");
                set.remove("created_at");
                let mut filter = self.base();
                filter.insert("_id", *id);
                updates.push(collection.update_one(filter, doc! { "$set": set }));
            }
            let results =
                try_join_all(updates.into_iter().map(|update| async { update.await })).await?;
            counts.updated += results.iter().map(|r| r.matched_count).sum::<u64>();
        }
        for block in plan.delete.chunks(MAX_DELETE_IDS) {
            counts.deleted += self.delete_many(block).await?;
        }
        Ok(counts)
    }
}

/// Impostazioni della rubrica del tenant; senza documento, i predefiniti.
pub async fn load_contacts_settings(db: &Database) -> Result<ContactsSettings, TelephonyError> {
    Ok(db
        .collection::<ContactsSettings>(SETTINGS_COLLECTION)
        .find_one(doc! { "_id": CONTACTS_SETTINGS_ID })
        .await?
        .unwrap_or_default())
}

/// Salva le impostazioni della rubrica (un solo documento `contacts`).
pub async fn save_contacts_settings(
    db: &Database,
    settings: &ContactsSettings,
) -> Result<(), TelephonyError> {
    let mut document = mongodb::bson::to_document(settings)
        .map_err(|error| TelephonyError::InvalidValue(error.to_string()))?;
    document.insert("_id", CONTACTS_SETTINGS_ID);
    db.collection::<Document>(SETTINGS_COLLECTION)
        .replace_one(doc! { "_id": CONTACTS_SETTINGS_ID }, document)
        .upsert(true)
        .await?;
    Ok(())
}
