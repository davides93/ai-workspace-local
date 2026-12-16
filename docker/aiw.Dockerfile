# Il daemon `aiw` con la UI web, in un'immagine sola (linux/amd64 e linux/arm64).
# Pubblicata su ghcr.io da .github/workflows/docker.yml; si costruisce dalla radice del repository:
#   docker build -f docker/aiw.Dockerfile -t aiw .
# Per includere llama.cpp incorporato: --build-arg FEATURES=llama-embedded (build molto più lunga).

FROM node:22-bookworm-slim AS ui
WORKDIR /src/apps/ui
COPY apps/ui/package.json apps/ui/package-lock.json ./
RUN npm ci --no-audit --no-fund
COPY apps/ui ./
RUN npm run build

FROM rust:1-bookworm AS build
ARG FEATURES=""
RUN apt-get update \
 && apt-get install -y --no-install-recommends build-essential cmake pkg-config libclang-dev \
 && rm -rf /var/lib/apt/lists/*
WORKDIR /src
COPY . .
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo build --release -p aiw-cli ${FEATURES:+--features "$FEATURES"} \
 && install -D target/release/aiw /out/aiw

FROM debian:bookworm-slim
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
