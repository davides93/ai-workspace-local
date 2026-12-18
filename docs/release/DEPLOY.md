# Deploy interno al repository

Tutto si pubblica dentro il repository: **GitHub Releases** (installer e daemon) e **GHCR** (immagini).

| Cosa | Dove | Workflow |
|---|---|---|
| DMG macOS, EXE Windows, daemon Linux/Windows (+ arm64, CUDA, Vulkan opzionali) | GitHub Release | `release.yml` |
| Daemon `aiw` + UI web (linux/amd64, linux/arm64) | `ghcr.io/davides93/aiw` | `docker.yml` |
| Browser dell'agente (linux/amd64, linux/arm64) | `ghcr.io/davides93/aiw-agent-computer` | `docker.yml` |
| iOS (TestFlight), Android (Play), Mac App Store | store | `store.yml` |

## Come si pubblica una beta

1. Merge su `main` della PR di versione (`Cargo.toml`, note in `docs/release-notes/<tag>.md`, CHANGELOG).
2. Actions → **Release** → Run workflow su `main`, input `tag` = `v0.5.0-beta.N`. Costruisce, crea il tag, pubblica la release
   e, a release pubblicata, lancia il job `images` (GHCR). Il push diretto dei tag non serve.
3. Actions → **Store** su `main` per TestFlight / Play.
4. Se solo le immagini sono fallite: Actions → **Immagini su GHCR** → input `tag`. Senza `tag` costruisce senza pubblicare (prova).

Tag delle immagini: `0.5.0-beta.16`, `beta` (pre-release) o `latest` (stabili), `sha-<commit>`.
Il pacchetto GHCR nasce privato: la prima volta va reso visibile da Packages → Package settings se serve.

## Provare il daemon in contenitore

```
docker run --rm -p 127.0.0.1:7777:7777 -v aiw-data:/data ghcr.io/davides93/aiw:beta
```

Il codice di pairing compare nei log. L'immagine non incorpora llama.cpp: usa un runtime esterno (Ollama, llama-server) o
costruisci con `--build-arg FEATURES=llama-embedded`.
