//! Cornici del protocollo (§9.2): 4 byte di lunghezza (`u32` big-endian)
//! seguiti da JSON UTF-8, al più [`MAX_FRAME`] byte in entrambe le direzioni.

use std::io::Read;

use serde::Serialize;
use serde::de::DeserializeOwned;

/// Lunghezza massima del JSON di una cornice: 1 MiB.
pub const MAX_FRAME: usize = 1 << 20;

/// Errore di una cornice. Il testo è nostro: il dettaglio di serde non esce.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum FrameError {
    /// Lunghezza oltre [`MAX_FRAME`]: chi legge chiude senza leggere il resto.
    #[error("messaggio troppo grande")]
    TooLarge,
    /// Flusso finito o interrotto prima della fine della cornice.
    #[error("messaggio interrotto")]
    Truncated,
    /// JSON non valido o non conforme al protocollo.
    #[error("messaggio non valido")]
    Json,
}

/// Cornice completa (lunghezza e JSON) di un messaggio.
pub fn encode(msg: &impl Serialize) -> Result<Vec<u8>, FrameError> {
    let json = serde_json::to_vec(msg).map_err(|_| FrameError::Json)?;
    let len = u32::try_from(json.len()).map_err(|_| FrameError::TooLarge)?;
    if json.len() > MAX_FRAME {
        return Err(FrameError::TooLarge);
    }
    let mut out = Vec::with_capacity(4 + json.len());
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(&json);
    Ok(out)
}

/// Lunghezza dichiarata da un'intestazione, se ammessa.
pub fn checked_len(header: [u8; 4]) -> Result<usize, FrameError> {
    let len = u32::from_be_bytes(header) as usize;
    if len > MAX_FRAME {
        return Err(FrameError::TooLarge);
    }
    Ok(len)
}

/// Legge una cornice e ne restituisce il JSON (senza interpretarlo).
pub fn read_sync(reader: &mut impl Read) -> Result<Vec<u8>, FrameError> {
    let mut header = [0u8; 4];
    reader
        .read_exact(&mut header)
        .map_err(|_| FrameError::Truncated)?;
    let len = checked_len(header)?;
    let mut json = vec![0u8; len];
    reader
        .read_exact(&mut json)
        .map_err(|_| FrameError::Truncated)?;
    Ok(json)
}

/// Interpreta il JSON di una cornice.
pub fn decode<T: DeserializeOwned>(json: &[u8]) -> Result<T, FrameError> {
    serde_json::from_slice(json).map_err(|_| FrameError::Json)
}

/// Legge una cornice da un flusso asincrono (lato server).
#[cfg(feature = "client")]
pub async fn read_async(
    reader: &mut (impl tokio::io::AsyncRead + Unpin),
) -> Result<Vec<u8>, FrameError> {
    use tokio::io::AsyncReadExt;
    let mut header = [0u8; 4];
    reader
        .read_exact(&mut header)
        .await
        .map_err(|_| FrameError::Truncated)?;
    let len = checked_len(header)?;
    let mut json = vec![0u8; len];
    reader
        .read_exact(&mut json)
        .await
        .map_err(|_| FrameError::Truncated)?;
    Ok(json)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::{Checked, ChildMsg};

    #[test]
    fn frame_roundtrip() {
        let msg = ChildMsg::Checked(Checked {});
        let bytes = encode(&msg).unwrap();
        assert_eq!(&bytes[..4], &(bytes.len() as u32 - 4).to_be_bytes());
        assert_eq!(&bytes[4..], br#"{"t":"checked"}"#);
        let mut two = bytes.clone();
        two.extend_from_slice(&bytes);
        let mut reader = two.as_slice();
        for _ in 0..2 {
            let json = read_sync(&mut reader).unwrap();
            assert_eq!(decode::<ChildMsg>(&json).unwrap(), msg);
        }
        assert_eq!(read_sync(&mut reader), Err(FrameError::Truncated));
    }

    #[test]
    fn frame_rejects_over_1_mib() {
        assert_eq!(MAX_FRAME, 1 << 20);
        // In lettura: l'intestazione basta, il resto non si legge.
        let mut reader: &[u8] = &((MAX_FRAME as u32) + 1).to_be_bytes();
        assert_eq!(read_sync(&mut reader), Err(FrameError::TooLarge));
        let mut reader: &[u8] = &u32::MAX.to_be_bytes();
        assert_eq!(read_sync(&mut reader), Err(FrameError::TooLarge));
        // Esattamente 1 MiB passa.
        let mut exact = (MAX_FRAME as u32).to_be_bytes().to_vec();
        exact.extend(std::iter::repeat_n(b' ', MAX_FRAME));
        assert_eq!(read_sync(&mut exact.as_slice()).unwrap().len(), MAX_FRAME);
        // In scrittura: una stringa che porta il JSON oltre 1 MiB.
        let big = "x".repeat(MAX_FRAME);
        assert_eq!(encode(&big), Err(FrameError::TooLarge));
        let fits = "x".repeat(MAX_FRAME - 2);
        assert_eq!(encode(&fits).unwrap().len(), 4 + MAX_FRAME);
    }

    #[test]
    fn frame_truncated() {
        let mut reader: &[u8] = &[0, 0];
        assert_eq!(read_sync(&mut reader), Err(FrameError::Truncated));
        let mut reader: &[u8] = &[];
        assert_eq!(read_sync(&mut reader), Err(FrameError::Truncated));
        let mut bytes = encode(&ChildMsg::Checked(Checked {})).unwrap();
        bytes.pop();
        assert_eq!(read_sync(&mut bytes.as_slice()), Err(FrameError::Truncated));
    }

    #[test]
    fn frame_invalid_json() {
        let mut bytes = 3u32.to_be_bytes().to_vec();
        bytes.extend_from_slice(b"{x}");
        let json = read_sync(&mut bytes.as_slice()).unwrap();
        assert_eq!(decode::<ChildMsg>(&json), Err(FrameError::Json));
        assert_eq!(decode::<ChildMsg>(b""), Err(FrameError::Json));
        assert_eq!(decode::<ChildMsg>(&[0xff, 0xfe]), Err(FrameError::Json));
        assert_eq!(
            decode::<ChildMsg>(br#"{"t":"checked","x":1}"#),
            Err(FrameError::Json)
        );
        assert_eq!(FrameError::Json.to_string(), "messaggio non valido");
    }
}
