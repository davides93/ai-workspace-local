// Italian messages of "containers": the guided check of Docker (a computer for the agents). One entry per line.
export const containersIt = {
  "containers.voce_menu": "Un computer per i tuoi agenti",
  "containers.titolo": "Un computer per i tuoi agenti",
  "containers.intro":
    "I collaboratori che lavorano da soli hanno bisogno di un posto tutto loro, separato dai tuoi file: un container. Qui controllo se questo computer può ospitarlo.",
  "containers.errore": "Non riesco a controllare Docker: {error}",
  "containers.riprova": "Riprova",
  "containers.controlla_ancora": "Controlla di nuovo",
  "containers.controllo_automatico":
    "Controllo da solo ogni pochi secondi: quando hai finito, questa pagina si aggiorna.",
  "containers.pronto_titolo": "{name} è pronto",
  "containers.pronto_testo":
    "{name} {version} è attivo e ha tutto il necessario{resources}. Non ho cambiato nulla su questo computer.",
  "containers.fermo_titolo": "{name} è installato ma spento",
  "containers.fermo_testo": "Apri l'app Docker Desktop e aspetta che dica che è in esecuzione.",
  "containers.fermo_testo_linux": "Avvia il servizio Docker (di solito con «sudo systemctl start docker»).",
  "containers.manca_titolo": "Docker non c'è ancora",
  "containers.manca_testo": "Installa Docker Desktop, aprilo una volta e torna qui. È gratuito per uso personale.",
  "containers.manca_testo_linux": "Installa Docker Engine, avvialo e torna qui.",
  "containers.manca_link": "Scarica Docker Desktop",
  "containers.manca_link_linux": "Come installare Docker Engine",
  "containers.compose_titolo": "Manca «Compose»",
  "containers.compose_testo":
    "{name} è attivo ma senza il componente «Compose», che serve a far partire insieme i pezzi del computer dell'agente.",
  "containers.compose_link": "Come installare Docker Compose",
  "containers.telefono_titolo": "I container stanno sul computer",
  "containers.telefono_testo":
    "Su un telefono non si può avviare Docker. Se colleghi questo telefono a un computer con Docker, i tuoi collaboratori lavorano lì.",
} as const;
