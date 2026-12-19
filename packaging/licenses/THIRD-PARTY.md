# Componenti di terze parti in `muspell`

`muspell` (l'esecutore isolato degli script) incorpora, collegati staticamente, i
componenti seguenti. Le versioni sono quelle di `Cargo.lock` di questa versione.

## malachite (LGPL-3.0-only)

Numeri grandi, usati da RustPython. Autori: Mikhail Hogrefe (`malachite-base`,
`-nz`, `-q`) e Steve Shi (`malachite-bigint`). Sorgente: https://github.com/mhogrefe/malachite

| Crate | Versione | Licenza |
|---|---|---|
| `malachite-base` | 0.12.0 | LGPL-3.0-only |
| `malachite-nz` | 0.12.0 | LGPL-3.0-only |
| `malachite-q` | 0.12.0 | LGPL-3.0-only |
| `malachite-bigint` | 0.12.0 | LGPL-3.0-only |

I testi della licenza sono in `licenses/LGPL-3.0` e in `licenses/GPL-3.0` (la
LGPL-3.0 incorpora la GPL-3.0). I crate non portano una copia dei testi: sono
i testi ufficiali della Free Software Foundation.

**Ricollegamento (LGPL-3.0, sezione 4).** Il sorgente completo di YggdrasilPBX,
con `Cargo.lock`, è pubblico all'indirizzo
https://github.com/fazzinipierluigi/YggdrasilPBX. Chi lo desidera può sostituire
`malachite` con una versione modificata (per esempio con una voce `[patch]` nel
`Cargo.toml` della radice) e ricostruire `muspell` e l'intero tarball con
`packaging/build-release.sh`: il binario risultante si installa al posto di
quello distribuito.

## mt19937 3.3.0 (BSD a tre clausole)

Generatore di numeri casuali di RustPython (https://github.com/RustPython/mt19937).
Avviso di copyright e licenza, riprodotti come richiede la licenza per le
distribuzioni in forma binaria:

```
Copyright (C) 1997 - 2002, Makoto Matsumoto and Takuji Nishimura,
All rights reserved.

Redistribution and use in source and binary forms, with or without
modification, are permitted provided that the following conditions
are met:

  1. Redistributions of source code must retain the above copyright
  notice, this list of conditions and the following disclaimer.

  2. Redistributions in binary form must reproduce the above copyright
  notice, this list of conditions and the following disclaimer in the
  documentation and/or other materials provided with the distribution.

  3. The names of its contributors may not be used to endorse or promote
  products derived from this software without specific prior written
  permission.

THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS
"AS IS" AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT
LIMITED TO, THE IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR
A PARTICULAR PURPOSE ARE DISCLAIMED.  IN NO EVENT SHALL THE COPYRIGHT OWNER OR
CONTRIBUTORS BE LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL,
EXEMPLARY, OR CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO,
PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR
PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF
LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING
NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS
SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
```

## Libreria standard di Python (PSF License 2.0)

I sorgenti Python congelati dentro `muspell` (cartella `muspell/pylib/` del
repository) vengono dalla libreria standard di CPython tramite il crate
`rustpython-pylib` 0.6.0. Il testo della licenza è in `licenses/PSF-LICENSE`.

## RustPython (MIT)

L'interprete (`rustpython-vm` 0.6.0 e crate collegati) è distribuito con licenza
MIT, come YggdrasilPBX.
