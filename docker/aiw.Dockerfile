# Il daemon `aiw` con la UI web, in un'immagine sola (linux/amd64 e linux/arm64).
# Pubblicata su ghcr.io da .github/workflows/docker.yml; si costruisce dalla radice del repository:
#   docker build -f docker/aiw.Dockerfile -t aiw .
# Per includere llama.cpp incorporato: --build-arg FEATURES=llama-embedded (build molto più lunga).

FROM node:24-bookworm-slim@sha256:57701ab7c5e907b8a28c043c4ae5dad66156fc2016bc05602f07d688cf2c0202 AS ui
WORKDIR /src/apps/ui
COPY apps/ui/package.json apps/ui/package-lock.json ./
RUN npm ci --no-audit --no-fund
COPY apps/ui ./
RUN npm run build

FROM lukemathwalker/cargo-chef:0.1.78-rust-1.100.0-bookworm@sha256:9573268a2a874efc1c755a0094a50c25988b2c6a0b7a520ddb7fd08d868d1c43 AS chef
WORKDIR /src

FROM chef AS planner
COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
COPY apps/desktop/src-tauri/Cargo.toml apps/desktop/src-tauri/build.rs ./apps/desktop/src-tauri/
COPY apps/desktop/src-tauri/src ./apps/desktop/src-tauri/src
COPY apps/desktop/plugins/tauri-plugin-aiw-native/Cargo.toml apps/desktop/plugins/tauri-plugin-aiw-native/build.rs ./apps/desktop/plugins/tauri-plugin-aiw-native/
COPY apps/desktop/plugins/tauri-plugin-aiw-native/src ./apps/desktop/plugins/tauri-plugin-aiw-native/src
RUN cargo chef prepare --recipe-path recipe.json

FROM chef AS cacher
RUN apt-get update \
 && apt-get install -y --no-install-recommends build-essential cmake pkg-config libclang-dev \
 && rm -rf /var/lib/apt/lists/*
ARG FEATURES=""
COPY --from=planner /src/recipe.json recipe.json
RUN cargo chef cook --release --locked -p aiw-cli ${FEATURES:+--features "$FEATURES"} --recipe-path recipe.json

FROM cacher AS build
ARG FEATURES=""
COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
COPY apps/desktop/src-tauri/Cargo.toml apps/desktop/src-tauri/build.rs ./apps/desktop/src-tauri/
COPY apps/desktop/src-tauri/src ./apps/desktop/src-tauri/src
COPY apps/desktop/plugins/tauri-plugin-aiw-native/Cargo.toml apps/desktop/plugins/tauri-plugin-aiw-native/build.rs ./apps/desktop/plugins/tauri-plugin-aiw-native/
COPY apps/desktop/plugins/tauri-plugin-aiw-native/src ./apps/desktop/plugins/tauri-plugin-aiw-native/src
COPY docs/evals/esempio.yaml ./docs/evals/esempio.yaml
COPY scripts/train/trl_train.py ./scripts/train/trl_train.py
RUN cargo build --release --locked -p aiw-cli ${FEATURES:+--features "$FEATURES"} \
 && install -D target/release/aiw /out/aiw

FROM debian:bookworm-slim@sha256:8fc23199a66929a35c183c2592c022cd5a99f07fd512fc0e1b9cee4b7329fe2c
RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates tini \
 && rm -rf /var/lib/apt/lists/* \
 && useradd --uid 1000 --create-home --shell /usr/sbin/nologin aiw \
 && mkdir /data && chown aiw:aiw /data
COPY --from=build /out/aiw /usr/local/bin/aiw
COPY --from=ui /src/apps/ui/dist /usr/share/aiw/ui
ENV AIW_HOME=/data AIW_UI_DIR=/usr/share/aiw/ui
USER aiw
VOLUME /data
EXPOSE 7777
ENTRYPOINT ["/usr/bin/tini", "--", "aiw"]
# --lan: nel contenitore il daemon deve ascoltare su tutte le interfacce; l'accesso resta protetto dal codice di pairing
# (stampato nei log). Pubblica la porta solo dove serve, p. es. -p 127.0.0.1:7777:7777.
CMD ["serve", "--lan", "--port", "7777"]
