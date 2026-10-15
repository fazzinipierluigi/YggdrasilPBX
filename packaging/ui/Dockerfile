# Immagine di build della UI web (packaging/ui/build-site.sh). Tutti gli
# strumenti della UI vivono solo qui, mai sull'host. Versioni e hash in
# packaging/ui/versions.env, passati come --build-arg da build-site.sh.
#
# Base: immagine ufficiale rust con la toolchain di packaging/versions.env
# (RUST_TOOLCHAIN), fissata per digest (RUST_IMAGE_DIGEST).
ARG RUST_TOOLCHAIN
ARG RUST_IMAGE_DIGEST
FROM rust:${RUST_TOOLCHAIN}@${RUST_IMAGE_DIGEST}

ARG CARGO_LEPTOS_VERSION
ARG UI_CLI_VERSION
ARG WASM_BINDGEN_VERSION
ARG WASM_OPT_VERSION
ARG TAILWIND_VERSION
ARG TAILWIND_LINUX_X64_SHA256

RUN rustup target add wasm32-unknown-unknown

# cargo-leptos con `no_downloads`: a build non scarica strumenti, usa quelli
# del PATH (wasm-bindgen, wasm-opt, tailwindcss) installati qui sotto con le
# versioni fissate.
RUN cargo install --locked --features no_downloads "cargo-leptos@${CARGO_LEPTOS_VERSION}" \
    && cargo install --locked "ui-cli@${UI_CLI_VERSION}" \
    && cargo install --locked "wasm-bindgen-cli@${WASM_BINDGEN_VERSION}" \
    && cargo install --locked "wasm-opt@${WASM_OPT_VERSION}" \
    && rm -rf /usr/local/cargo/registry /usr/local/cargo/git

# Tailwind CSS standalone (nessun Node), verificato con l'hash pubblicato nel
# sha256sums.txt della release.
RUN curl -fsSL -o /usr/local/bin/tailwindcss \
        "https://github.com/tailwindlabs/tailwindcss/releases/download/${TAILWIND_VERSION}/tailwindcss-linux-x64" \
    && echo "${TAILWIND_LINUX_X64_SHA256}  /usr/local/bin/tailwindcss" | sha256sum -c - \
    && chmod 0755 /usr/local/bin/tailwindcss

# Gli strumenti devono rispondere con le versioni attese (log della build).
RUN cargo leptos --version && ui --version && wasm-bindgen --version \
    && wasm-opt --version && tailwindcss --help | head -n 1
