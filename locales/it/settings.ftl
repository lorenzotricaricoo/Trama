# Schermata Impostazioni (frontend). I messaggi di errore sono `settings-error-` seguito dal
# codice restituito dal core, con `_` scritto come `-`; gli errori dei provider sono in providers.ftl.

settings-sections = Sezioni delle impostazioni
settings-loading = Caricamento delle impostazioni…
settings-notices-failed = Non riesco a leggere gli avvisi all’avvio.
settings-section-general = Generali
settings-section-providers = Provider e modelli
settings-section-transcription = Trascrizione
settings-section-recording = Registrazione
settings-section-data = Dati e privacy
settings-section-appearance = Aspetto
settings-section-claude = Claude (MCP)
settings-section-profile = Profilo
settings-cancel = Annulla
settings-save = Salva
settings-edit = Modifica

## Generali

settings-interface-language = Lingua dell'interfaccia
settings-interface-language-desc = La lingua di menu, pulsanti e messaggi.
settings-language-system = { $platform ->
    [windows] Come Windows
   *[other] Come macOS
}
settings-group-startup = Avvio
settings-open-at-login = Apri all'accesso
settings-open-at-login-desc = { $platform ->
    [windows] Trama si avvia nell'area di notifica, senza aprire la finestra, così la scorciatoia e l'icona sono pronte.
   *[other] Trama si avvia nella barra dei menu, senza aprire la finestra, così la scorciatoia e il menu sono pronti.
}
settings-group-notifications = Notifiche
settings-notify-doubts = Avvisami dei nuovi dubbi
settings-notify-doubts-desc = Una notifica quando il curatore chiede qualcosa di cui non è sicuro, mentre Trama è in secondo piano.
settings-meeting-language = Lingua delle riunioni
settings-meeting-language-desc = La lingua in cui si svolgono le tue riunioni. Trascrizioni e riassunti la usano; non viene mai indovinata.
settings-theme = Tema
settings-theme-system = Sistema
settings-theme-light = Chiaro
settings-theme-dark = Scuro
settings-accent = Colore di accento
settings-accent-desc = Il colore di pulsanti, selezioni e indicatori. Il rosso resta riservato alla registrazione.
settings-accent-preview = Anteprima
settings-reduce-transparency = Riduci trasparenza
settings-reduce-transparency-desc = Rende la finestra opaca, così la scrivania non si vede più attraverso.
settings-reduce-transparency-system = { $platform ->
    [windows] Attiva perché Effetti di trasparenza è disattivato in Windows (Impostazioni › Accessibilità › Effetti visivi).
   *[other] Attiva perché Riduci trasparenza è attivo in macOS (Impostazioni di Sistema › Accessibilità › Schermo).
}
settings-accent-lime = Lime
settings-accent-blue = Blu
settings-accent-purple = Viola
settings-accent-pink = Rosa
settings-accent-red = Rosso
settings-accent-orange = Arancione
settings-accent-yellow = Giallo
settings-accent-green = Verde
settings-accent-graphite = Grafite
settings-group-accessibility = Accessibilità
settings-reduce-motion = Riduci movimento
settings-reduce-motion-desc = Toglie animazioni e transizioni dell'interfaccia.
settings-reduce-motion-system = { $platform ->
    [windows] Attivo perché Effetti animazione è disattivato in Windows (Impostazioni › Accessibilità › Effetti visivi).
   *[other] Attivo perché Riduci movimento è attivo in macOS (Impostazioni di Sistema › Accessibilità › Schermo).
}

## Provider e modelli

settings-group-providers = Provider
settings-providers-desc = { $platform ->
    [windows] Qualsiasi servizio compatibile con OpenAI, gateway aziendale o server locale. Le chiavi API restano in Gestione credenziali di Windows e non vengono più mostrate.
   *[other] Qualsiasi servizio compatibile con OpenAI, gateway aziendale o server locale. Le chiavi API restano nel Portachiavi di macOS e non vengono più mostrate.
}
settings-providers-empty = Nessun provider. Aggiungine uno per generare i riassunti.
settings-providers-failed = Non riesco a leggere i provider e i modelli scelti per ogni attività.
settings-profile-failed = Non riesco a leggere il tuo profilo.
settings-profile-reload-failed = Non riesco a rileggere il tuo profilo: quello che scrivi qui resta.
settings-budget-failed = Non riesco a leggere quanto è stato speso questo mese.
settings-held-failed = Non riesco a leggere l’audio ancora conservato.
settings-provider-add = Aggiungi provider
settings-provider-add-confirm = Aggiungi
settings-provider-test = Prova la connessione
settings-provider-testing = Prova in corso…
# $count: modelli nel catalogo.
settings-provider-test-ok = Connesso: { $count ->
    [one] un modello disponibile.
   *[other] { $count } modelli disponibili.
}
settings-provider-edit = Modifica { $name }
settings-provider-remove = Rimuovi { $name }
settings-provider-remove-title = Rimuovere { $name }?
settings-provider-remove-body = { $platform ->
    [windows] La sua chiave API viene cancellata da Gestione credenziali e le attività che usano uno dei suoi modelli restano senza modello. Quanto hanno speso finora i modelli resta nella spesa del mese.
   *[other] La sua chiave API viene cancellata dal Portachiavi e le attività che usano uno dei suoi modelli restano senza modello. Quanto hanno speso finora i modelli resta nella spesa del mese.
}
settings-provider-remove-confirm = Rimuovi provider
settings-provider-dialog-add = Aggiungi un provider
settings-provider-dialog-edit = Modifica { $name }
settings-provider-name = Nome
settings-provider-url = Indirizzo
settings-provider-url-desc = { $platform ->
    [windows] L'URL di base dell'API, per esempio https://api.example.com/v1. Il semplice http:// funziona solo per server su questo computer o sulla rete locale.
   *[other] L'URL di base dell'API, per esempio https://api.example.com/v1. Il semplice http:// funziona solo per server su questo Mac o sulla rete locale.
}
settings-provider-needs-key = Questo provider richiede una chiave API
settings-provider-key = Chiave API
settings-provider-key-desc = { $platform ->
    [windows] Salvata in Gestione credenziali di Windows.
   *[other] Salvata nel Portachiavi di macOS.
}
settings-provider-key-replace = { $platform ->
    [windows] Una chiave è salvata in Gestione credenziali. Scrivine una nuova solo per sostituirla. Un nuovo indirizzo su un altro server richiede una nuova chiave.
   *[other] Una chiave è salvata nel Portachiavi. Scrivine una nuova solo per sostituirla. Un nuovo indirizzo su un altro server richiede una nuova chiave.
}
settings-key-none = Nessuna chiave richiesta
settings-key-stored = { $platform ->
    [windows] Chiave in Gestione credenziali
   *[other] Chiave nel Portachiavi
}
settings-key-missing = Chiave mancante
settings-provider-connected = Connesso · { $count ->
    [one] { $count } modello
   *[other] { $count } modelli
}
settings-provider-untested = Non ancora provato
# $count: modelli; $date: ultima lettura del catalogo.
settings-catalog-fetched = { $count ->
    [one] Un modello
   *[other] { $count } modelli
}, letto { $date }
settings-models = { $count ->
    [0] Modelli
    [one] Un modello
   *[other] { $count } modelli
}
settings-models-list = Modelli
settings-models-empty = Nessun modello. Prova la connessione per leggere il catalogo, o aggiungi un modello a mano.
settings-model-add = Aggiungi modello a mano
settings-model-edit = Modifica { $model }
settings-model-limits = Contesto { $context } · risposta { $output } token
settings-model-context-unknown = Dimensione del contesto sconosciuta
settings-model-unlisted = Non nel catalogo
settings-model-prices = { $input } in ingresso · { $output } in uscita per milione di token
settings-model-no-price = Nessun prezzo
settings-model-dialog-add = Aggiungi un modello
settings-model-dialog-edit = { $model }
settings-model-id = Id del modello
settings-model-context = Finestra di contesto (token)
settings-model-output = Risposta più lunga (token)
settings-model-from-catalog = { $value } nel catalogo
settings-model-input-price = Prezzo per milione di token di prompt
settings-model-output-price = Prezzo per milione di token di risposta
settings-model-reasoning = Ragionamento
settings-model-reasoning-desc = Quanto il modello pensa prima di rispondere, nella parola che usa il suo provider: per esempio low, medium o high, e off, none o minimal per ridurlo. Viene mandata a ogni richiesta. Vuoto: decide il modello. Meno ragionamento è più veloce e costa meno; «Prova questo modello» dice se il risultato regge.
# In the row of a model that has one. $level is the provider's word, for example "low".
settings-model-reasoning-set = Ragionamento { $level }
settings-model-dialog-hint = Lascia vuoto un campo per usare il valore del catalogo, o per lasciare il prezzo sconosciuto. I prezzi servono solo a tenere traccia dei costi.

settings-group-tasks = Modello per attività
settings-tasks-desc = Ogni attività usa il modello che scegli per lei.
settings-task-summary = Riassunti
settings-task-summary-desc = Titolo, riassunto e punti chiave di ogni riunione. Basta un modello piccolo ed economico.
settings-task-no-model = Nessun modello
settings-task-extraction = Curatore
settings-task-extraction-desc = Assegna ogni fonte ai progetti e trova persone, decisioni, azioni, requisiti e domande aperte. Basta un modello piccolo ed economico.
# A task's description with the model recommended for it; $description: the task's description, $model: the model's id.
settings-task-recommended = { $description } Si consiglia { $model }.
settings-task-model-option = { $provider } › { $model }
settings-task-uncalibrated = { $model } non è ancora calibrato per il curatore: applica da solo solo le modifiche di cui è più sicuro e ne manda di più alla tua revisione.
settings-task-page_writing = Pagine
settings-task-page_writing-desc = Scrive le pagine dei progetti e delle persone da quello che il curatore ha trovato. Un modello più potente scrive pagine migliori.
settings-task-answers = Risposte
settings-task-answers-desc = Risponde alle tue domande in Chiedi, dai tuoi meeting, dalle tue note e dai tuoi documenti. La domanda e i passaggi trovati vengono mandati a questo modello.
settings-task-embeddings = Embedding
settings-task-embeddings-desc = Permette a Chiedi di trovare quello che i tuoi meeting, le tue note e i tuoi documenti dicono con altre parole. Il testo di tutta la libreria viene mandato a questo modello per essere indicizzato, e anche ogni domanda. Un modello su questo computer non manda niente fuori.
# The check of the embeddings model, run when it is chosen: one short invented text.
# $model: the model's id; $dimensions: the length of its vectors.
settings-embeddings-checking = Verifico che { $model } crei embedding…
settings-embeddings-works = { $model } crea embedding: vettori di { $dimensions } numeri.
# A che punto è l'indicizzazione della libreria per il modello degli embedding. , : pezzi di testo.
settings-embeddings-index-waiting = La libreria verrà indicizzata in sottofondo, quando non c'è altro in corso.
settings-embeddings-indexing = Indicizzo la libreria in sottofondo: { $done } di { $total } pezzi.
settings-embeddings-indexed = La libreria è indicizzata: { $total } pezzi. Chiedi trova anche quello che è detto con altre parole.
settings-embeddings-index-stopped = L'indicizzazione si è fermata. Riparte da sola tra qualche minuto; fino ad allora Chiedi cerca per parole.

# "Prova questo modello" (#375): i testi inventati inclusi nell'app attraverso i passi veri di un compito.
settings-model-check = Prova questo modello
settings-model-check-again = Prova di nuovo
# The group of the check, for assistive technologies; $model: the model's id.
settings-model-check-label = Prova di { $model }
settings-model-check-estimating = Calcolo di quanto costa la prova…
# $model: the model's id; $texts: how many invented texts; $requests: about how many calls; $tokens: about how many tokens; $cost: about what it costs.
settings-model-check-confirm = La prova chiama { $model } { $requests ->
    [one] una volta
   *[other] circa { $requests } volte
} con { $texts ->
    [one] un breve testo inventato
   *[other] { $texts } brevi testi inventati
} attraverso i passi veri di questo compito: circa { $tokens } token, circa { $cost }. Conta nel budget mensile.
settings-model-check-confirm-unpriced = La prova chiama { $model } { $requests ->
    [one] una volta
   *[other] circa { $requests } volte
} con { $texts ->
    [one] un breve testo inventato
   *[other] { $texts } brevi testi inventati
} attraverso i passi veri di questo compito: circa { $tokens } token. Il modello non ha un prezzo, quindi il costo non si conosce.
settings-model-check-start = Avvia la prova
settings-model-check-not-now = Non ora
settings-model-check-cancel = Annulla la prova
settings-model-check-starting = Avvio della prova…
# $step: the step's name (below); $source and $sources: which invented text, of how many.
settings-model-check-running = { $sources ->
    [one] Prova in corso: { $step }…
   *[other] Prova in corso: { $step }, testo { $source } di { $sources }…
}
settings-model-check-step-assignment = progetti
settings-model-check-step-extraction = estrazione
settings-model-check-step-filter = filtro
settings-model-check-step-linking = collegamenti agli elementi già noti
settings-model-check-step-summary = riassunto
settings-model-check-step-page = pagina
settings-model-check-cancelled = Prova annullata. Le chiamate già fatte contano nel budget.
settings-model-check-verdict-good = Adatto a questo compito
settings-model-check-verdict-warning = Utilizzabile, con un avviso
settings-model-check-verdict-not_usable = Non adatto a questo compito
# The reasons of the verdict. $step: a step's name; $found and $of: counts; $format: a request format; $threshold: a percentage.
settings-model-check-reason-no_structure = Il passo { $step } non ha mai avuto la risposta nella struttura richiesta.
settings-model-check-reason-quotes_not_found = Solo { $found } citazioni su { $of } sono state trovate parola per parola nel testo: quello che trova non si potrebbe mostrare dove è stato detto.
settings-model-check-reason-citations_not_given = Solo { $found } rimandi su { $of } puntano ai fatti dati alla pagina.
settings-model-check-reason-nothing_found = Non ha trovato nessuno dei { $of } fatti contenuti nei testi.
settings-model-check-reason-fallback_format = Risponde nella struttura richiesta solo quando la struttura è scritta nella richiesta ({ $format }), il che può essere meno affidabile.
settings-model-check-reason-retried = Al passo { $step } è servito chiedere più di una volta.
settings-model-check-reason-some_quotes_not_found = { $found } citazioni su { $of } sono state trovate parola per parola nel testo; le altre verrebbero scartate.
settings-model-check-reason-some_citations_not_given = { $found } rimandi su { $of } puntano ai fatti dati alla pagina; gli altri verrebbero scartati.
settings-model-check-reason-facts_missed = Ha trovato { $found } dei { $of } fatti contenuti nei testi.
settings-model-check-reason-nothing_confident = Nessun elemento ha raggiunto la sicurezza del { $threshold }% con cui il curatore agisce: ogni modifica aspetterebbe la tua revisione.
# The detail of a check, joined with " · ".
settings-model-check-format = Formato: { $format }
settings-model-check-quotes = Citazioni trovate: { $found } su { $of }
settings-model-check-citations = Rimandi a fatti dati: { $found } su { $of }
settings-model-check-facts = Fatti trovati: { $found } su { $of }
settings-model-check-confidence = Sicurezza { $min }–{ $max }%, mediana { $median }%: { $confident } su { $items } al { $threshold }% o più
settings-model-check-usage = { $seconds } s, { $requests ->
    [one] 1 chiamata
   *[other] { $requests } chiamate
}, { $tokens } token

# Profilo: l'utente, la persona con `is_me`.
settings-group-profile = Chi sei
settings-profile-desc = Il tuo nome e gli altri nomi con cui ti chiamano. Compari nella pagina Persone come tutti gli altri.
settings-profile-curator = La tua voce è la traccia del microfono: quando in un meeting dici «lo faccio io», il curatore assegna l'azione a te, e ti riconosce da questi nomi.
settings-profile-save = Salva
settings-profile-revert = Annulla le modifiche
settings-profile-saved = Salvato
profile-name = Nome
profile-name-placeholder = Nome e cognome
profile-role = Ruolo
profile-role-placeholder = Per esempio, product manager
profile-aliases = Altri nomi
profile-aliases-empty = Ancora nessuno
profile-aliases-desc = Un nome breve, un soprannome o come i colleghi scrivono il tuo nome. Premi Invio per aggiungerlo.
profile-alias-new = Nuovo altro nome
profile-alias-placeholder = Soprannome o nome breve
profile-alias-add = Aggiungi
# React Aria legge il nome dopo questa etichetta.
profile-alias-remove = Rimuovi

settings-group-budget = Consumi e budget
settings-budget-desc = Quanto costano i modelli linguistici questo mese, secondo i prezzi che imposti. Il mese inizia il giorno 1 (UTC).
settings-budget-month = Questo mese
settings-budget-spent-of = { $spent } di { $budget }
settings-budget-usage = { $requests ->
    [one] Una richiesta
   *[other] { $requests } richieste
}, { $input } token di prompt e { $output } di risposta
settings-budget-unpriced = { $count ->
    [one] Una richiesta ha usato un modello senza prezzo, quindi la spesa reale è più alta.
   *[other] { $count } richieste hanno usato modelli senza prezzo, quindi la spesa reale è più alta.
}
settings-budget-warning = Hai usato più del { $percent }% del budget di questo mese.
settings-budget-exceeded = Il budget di questo mese è esaurito. Le attività continuano perché il limite è disattivato.
settings-budget-exceeded-blocked = Il budget di questo mese è esaurito: le attività che richiedono un modello falliscono con un errore finché non lo aumenti o disattivi il limite.
settings-currency = Valuta
settings-currency-desc = Per prezzi e budget. Gli importi non vengono convertiti.
settings-budget-amount = Budget mensile
settings-budget-amount-desc = Lascia vuoto per non avere un budget.
settings-budget-warn = Avvisa dal
settings-budget-enforce = Fermati al budget
settings-budget-enforce-desc = Rifiuta le chiamate a un modello quando il budget è esaurito, anche a metà di un'attività, che allora fallisce con un errore. Funziona solo con modelli che hanno un prezzo: gli altri vengono rifiutati.
# $count: modelli scelti per un'attività senza prezzo; $models: i loro id.
settings-budget-price-missing = { $count ->
    [one] { $models } non ha un prezzo, quindi con il limite attivo le sue attività vengono rifiutate. Imposta i prezzi in Provider.
   *[other] { $models } non hanno un prezzo, quindi con il limite attivo le loro attività vengono rifiutate. Imposta i prezzi in Provider.
}

## Trascrizione

settings-group-transcription = Modello di trascrizione
settings-model-desc = { $platform ->
    [windows] Le riunioni vengono trascritte su questo computer: l'audio non lo lascia mai. Il modello si scarica una volta sola.
   *[other] Le riunioni vengono trascritte su questo Mac: l'audio non lo lascia mai. Il modello si scarica una volta sola.
}
settings-model-name = Parakeet Ultra
settings-model-spec = fp32 · { $size }
settings-model-fact-languages = 25 lingue
settings-model-fact-languages-desc = Europee, compreso l'italiano
settings-model-fact-local = { $platform ->
    [windows] Sul computer
   *[other] Sul Mac
}
settings-model-fact-local-desc = L'audio non lascia mai il computer
settings-model-fact-offline = Offline
settings-model-fact-offline-desc = Trascrive anche senza connessione
settings-model-state-missing = Non scaricato
settings-model-state-downloading = Download in corso
settings-model-state-verifying = Verifica in corso
settings-model-state-ready = Pronto
settings-model-state-corrupt = Danneggiato
settings-model-downloading = Download in corso
settings-model-verifying = Verifica dei file
settings-model-progress = { $done } di { $total }
settings-model-download = Scarica
settings-model-resume = Riprendi il download
settings-model-download-again = Scarica di nuovo
settings-model-pause = Metti in pausa
settings-model-cancel-check = Interrompi la verifica
settings-model-verify = Verifica i file
settings-model-remove = Rimuovi
settings-model-remove-title = Rimuovere il modello di trascrizione?
settings-model-remove-body = Le nuove riunioni non potranno essere trascritte finché non lo scarichi di nuovo (circa 2,5 GB). Le trascrizioni che hai già restano.
settings-model-remove-confirm = Rimuovi modello
settings-model-credit = Parakeet Ultra di Moondream, basato su NVIDIA Parakeet TDT 0.6B v3, con licenza CC BY 4.0.

## Registrazione

settings-microphone = Microfono
settings-microphone-desc = Seguire quello di sistema segue anche i suoi cambi durante una riunione.
settings-microphone-default = Predefinito di sistema
settings-microphone-missing = Microfono scelto (non collegato)
settings-microphone-refresh = Aggiorna i dispositivi
settings-group-shortcut = Scorciatoia globale
settings-shortcut = Avvia e ferma la registrazione
settings-shortcut-desc = Funziona da qualsiasi app, senza aprire Trama.
settings-shortcut-change = Cambia scorciatoia
settings-shortcut-stop = Annulla
settings-shortcut-press = Premi i tasti…
settings-shortcut-recording = Premi la nuova scorciatoia, con almeno { $keySuper }, { $keyAlt } o { $keyControl }. Premi Esc per annullare.
settings-shortcut-reset = Ripristina predefinita
settings-key-space = Spazio

## Dati e privacy

settings-group-retention = Conservazione dell'audio
settings-retention-desc = Trama conserva la trascrizione; l'audio è facoltativo.
settings-retention = Conserva l'audio delle riunioni
settings-retention-never = Mai
settings-retention-never-desc = Cancellato appena la trascrizione riesce.
settings-retention-7_days = 7 giorni
settings-retention-7_days-desc = Per riascoltare o controllare la trascrizione per una settimana.
settings-retention-30_days = 30 giorni
settings-retention-30_days-desc = Conservato per un mese dopo la trascrizione.
settings-retention-always = Sempre
settings-retention-always-desc = Conservato finché non cancelli la riunione. Occupa più spazio.
settings-retention-note = Senza audio una riunione non può essere trascritta di nuovo con un motore migliore. Trama chiede sempre prima di cancellare l'audio che hai già.
settings-retention-held = { $count ->
    [one] Una registrazione precedente a questo aggiornamento ha ancora l'audio: Trama lo conserva finché non confermi che l'impostazione vale anche per lei.
   *[other] { $count } registrazioni precedenti a questo aggiornamento hanno ancora l'audio: Trama lo conserva finché non confermi che l'impostazione vale anche per loro.
}
settings-retention-held-apply = Applica l'impostazione anche a queste
settings-retention-confirm-title = Cancellare l'audio che hai già?
settings-retention-confirm-now = { $count ->
    [one] L'audio di 1 registrazione verrà cancellato subito.
   *[other] L'audio di { $count } registrazioni verrà cancellato subito.
}
settings-retention-confirm-later = { $count ->
    [one] L'audio di 1 registrazione verrà cancellato { $days } giorni dopo la trascrizione.
   *[other] L'audio di { $count } registrazioni verrà cancellato { $days } giorni dopo la trascrizione.
}
settings-retention-confirm-undo = Trascrizioni e note restano. L'audio cancellato non si può recuperare: l'operazione non si può annullare.
settings-retention-confirm = Cancella l'audio
settings-group-leaves = { $platform ->
    [windows] Cosa esce dal computer
   *[other] Cosa esce dal Mac
}
settings-leaves-desc = Trama manda fuori solo il testo che serve a un compito, e solo al provider che hai scelto.
settings-leaves-audio = Audio
settings-leaves-audio-desc = { $platform ->
    [windows] Mai. Resta sul computer e viene trascritto qui.
   *[other] Mai. Resta sul Mac e viene trascritto qui.
}
settings-leaves-sources = Testo delle fonti
settings-leaves-sources-desc = Solo i passaggi che servono a una risposta, al provider scelto.
settings-leaves-index = Dati e indici
settings-leaves-index-desc = { $platform ->
    [windows] Sempre sul computer.
   *[other] Sempre sul Mac.
}
settings-group-library = Libreria
settings-library-desc = { $platform ->
    [windows] Le tue riunioni, le note e il loro audio, in una cartella su questo computer.
   *[other] Le tue riunioni, le note e il loro audio, in una cartella su questo Mac.
}
settings-group-logs = Log di diagnostica
settings-logs-desc = { $platform ->
    [windows] Cosa ha fatto Trama e cosa non ha funzionato, con id, conteggi e codici: mai quello che dicono riunioni, note e documenti. Un file al giorno, tenuto per sette giorni su questo computer.
   *[other] Cosa ha fatto Trama e cosa non ha funzionato, con id, conteggi e codici: mai quello che dicono riunioni, note e documenti. Un file al giorno, tenuto per sette giorni su questo Mac.
}
settings-library-reveal = { $platform ->
    [windows] Mostra in Esplora file
   *[other] Mostra nel Finder
}
settings-library-change = Cambia…
settings-library-default = Usa la posizione predefinita
settings-library-restart = Al prossimo avvio Trama apre la libreria in { $path }. La libreria attuale non viene spostata.
settings-library-overridden = La posizione è impostata da TRAMA_LIBRARY per lo sviluppo.
settings-library-confirm-title = Usare questa cartella per la libreria?
settings-library-confirm-body = Trama apre qui la libreria al prossimo avvio. Niente viene spostato o cancellato: per portare la libreria attuale, esci da Trama e sposta tu la sua cartella qui.
settings-library-confirm = Usa questa cartella
settings-warning-library-maybe-synced = Questa cartella potrebbe essere sincronizzata da iCloud Drive, che può danneggiare una libreria aperta. Una cartella fuori da Documenti e Scrivania è più sicura.
settings-warning-library-exists = Questa cartella contiene già una libreria di Trama: verrà aperta così com'è.

## Copie di sicurezza (Impostazioni › Dati e privacy)

settings-group-backups = Copie di sicurezza
settings-backups-desc = Copie della libreria, tenute in una cartella Backups nella cartella di Trama su questo computer, separata dalla libreria. Una copia contiene riunioni, note, trascrizioni, riassunti e quello che sa il curatore. Non contiene l'audio, i file conservati dei tuoi documenti, le chiavi dei provider né le impostazioni.
settings-backups-last = Ultima copia { $date }
settings-backups-count = { $count ->
    [one] 1 copia conservata
   *[other] { $count } copie conservate
}
settings-backups-none = Ancora nessuna copia
settings-backups-empty = Trama fa la prima qualche minuto dopo l'apertura, se non si sta registrando una riunione. Puoi anche farne una adesso.
settings-backups-now = Fai una copia ora
settings-backups-list = Copie della libreria
settings-backups-item = { $reason } · { $size }
settings-backups-reason-daily = Giornaliera
settings-backups-reason-before-migration = Prima di un aggiornamento
settings-backups-reason-manual = Fatta da te
settings-backups-reason-before-restore = Prima di un ripristino
settings-backups-rule = Trama fa una copia ogni giorno mentre è aperta, mai durante una registrazione, una prima che un aggiornamento cambi la libreria e una prima di ripristinare una copia. Tiene le ultime 7 copie giornaliere, le ultime 3 fatte prima di un aggiornamento e le ultime 3 fatte prima di un ripristino.
# $date: quando è stata fatta la copia.
settings-backups-restore = Ripristina…
settings-backups-restore-label = Ripristina la copia del { $date }…
settings-restore-confirm-title = Ripristinare la copia del { $date }?
settings-restore-confirm-body = La libreria torna com'era il { $date }. Le riunioni, le note e le modifiche fatte da allora non ci saranno più.
settings-restore-confirm-kept = Prima di ripristinare, Trama tiene la libreria com'è ora come copia di sicurezza, così puoi tornarci. I file audio e i file dei tuoi documenti non vengono toccati.
settings-restore-confirm = Ripristina
# Una libreria danneggiata, nell'avviso all'avvio ($backup: il nome del backup più recente).
settings-restore-damaged = Ripristina il backup più recente…
settings-restore-damaged-title = Ripristinare il backup più recente?
settings-restore-damaged-body = La libreria torna com'era in { $backup }. Ciò che è stato aggiunto o modificato dopo quella copia non ci sarà.
settings-restore-damaged-kept = I file danneggiati sono conservati così come sono, in una cartella accanto ai backup. I file audio e i file dei tuoi documenti non vengono toccati.
# Mostrato quando la finestra torna sulla Home ($folder: dove sono andati i file danneggiati).
settings-restored-notice = La libreria è tornata com'era il { $date }. La libreria com'era prima è conservata tra le copie di sicurezza.
settings-restored-damaged-notice = La libreria è tornata com'era il { $date }. I file danneggiati sono conservati in { $folder }.
settings-backups-failed = Non riesco a leggere le copie di sicurezza.

## Esportare la libreria (Impostazioni › Dati e privacy › Esportazione, #388)

settings-group-export = Esportazione
settings-export-desc = Una copia di quello che sa Trama in file che puoi leggere anche senza Trama, nella cartella che scegli: un file Markdown per ogni meeting, nota, documento, progetto e persona, una copia del file di ogni documento, la conoscenza in JSON e l'elenco di tutti i file con il loro checksum.
settings-export-leaves-out = Non contiene l'audio, le chiavi dei provider né le impostazioni, e non c'entra niente di quello che è nel cestino.
settings-export-now = Esporta la libreria…
settings-export-cancel = Annulla
settings-export-dialog-title = Scegli dove esportare la libreria
settings-export-progress-label = Esportazione della libreria
settings-export-progress = Esportazione… { $done } di { $total }
settings-export-done = Esportata in «{ $name }»: { $meetings ->
    [one] 1 meeting
   *[other] { $meetings } meeting
}, { $notes ->
    [one] 1 nota
   *[other] { $notes } note
}{ $documents ->
    [0] {""}
    [one] , 1 documento
   *[other] , { $documents } documenti
}, { $projects ->
    [one] 1 progetto
   *[other] { $projects } progetti
}, { $people ->
    [one] 1 persona
   *[other] { $people } persone
}.
settings-export-reveal = Mostra nella cartella
settings-export-cancelled = Esportazione annullata. Non è stato scritto niente.

## Ricominciare (Impostazioni › Dati e privacy › Libreria)

settings-start-over-reread = Rileggere tutto
settings-start-over-reread-desc = Tiene le tue riunioni, note e documenti e cancella ciò che il curatore ne ha ricavato: progetti, persone, dubbi, la cronologia. Poi rilegge ogni fonte.
settings-start-over-clear = Cancella ciò che sa il curatore…
settings-start-over-fresh = Ricominciare da zero
settings-start-over-fresh-desc = Sposta la libreria nel Cestino e ne crea una vuota. Le impostazioni, le chiavi dei provider e il modello di trascrizione restano.
settings-start-over-delete = Elimina la libreria…
settings-start-over-library-recording = Non mentre si registra una riunione: prima ferma la registrazione.
settings-start-over-library-transcribing = Non mentre si trascrive una riunione: aspetta che finisca, o annullala.
settings-start-over-goes = Va via
settings-start-over-stays = Resta
settings-clear-confirm-title = Cancellare ciò che sa il curatore?
settings-clear-confirm-goes = { $projects ->
    [one] 1 progetto
   *[other] { $projects } progetti
}, { $people ->
    [one] 1 persona
   *[other] { $people } persone
} e { $doubts ->
    [one] 1 dubbio
   *[other] { $doubts } dubbi
}, con ogni decisione, azione, requisito e domanda aperta, la cronologia, le note al curatore e le pagine.
settings-clear-confirm-stays = { $sources ->
    [one] 1 fonte
   *[other] { $sources } fonti
} con il loro audio e i riassunti{ $trash ->
    [0] {""}
    [one] {" "}(e 1 nel cestino)
   *[other] {" "}(e { $trash } nel cestino)
}; il tuo profilo; le impostazioni.
settings-clear-confirm-reread = { $sources ->
    [0] Non ci sono fonti da rileggere.
    [one] Poi il curatore rilegge la fonte. Servono più chiamate al provider, tutte contate nella spesa del mese.
   *[other] Poi il curatore rilegge le { $sources } fonti, una alla volta, dalla più vecchia; quelle nel cestino non vengono rilette. Ogni fonte richiede più chiamate al provider, tutte contate nella spesa del mese; se il budget è raggiunto, aspetta il mese dopo. In cima alla finestra si vede a che punto è.
}
settings-clear-confirm = Cancella e rileggi
settings-delete-confirm-title = Eliminare la libreria?
settings-delete-confirm-body = { $platform ->
    [windows] La cartella della libreria va nel Cestino e al suo posto c'è una libreria vuota. Finché il Cestino non viene svuotato, si può ripristinare da lì.
   *[other] La cartella della libreria va nel Cestino e al suo posto c'è una libreria vuota. Finché il Cestino non viene svuotato, si può ripristinare dal Finder.
}
settings-delete-confirm-goes = { $sources ->
    [one] 1 fonte
   *[other] { $sources } fonti
} con il loro audio{ $trash ->
    [0] {""}
    [one] {" "}(e 1 nel cestino)
   *[other] {" "}(e { $trash } nel cestino)
}, { $projects ->
    [one] 1 progetto
   *[other] { $projects } progetti
}, { $people ->
    [one] 1 persona
   *[other] { $people } persone
}, { $doubts ->
    [one] 1 dubbio
   *[other] { $doubts } dubbi
}: tutto ciò che c'è nella libreria.
settings-delete-confirm-stays = Il tuo profilo, le impostazioni, i provider con le loro chiavi, la spesa del mese e il modello di trascrizione.
settings-delete-confirm = Sposta nel Cestino
# Mostrato quando la finestra torna sulla Home.
settings-cleared-notice = { $sources ->
    [0] Ciò che sapeva il curatore è cancellato.
    [one] Ciò che sapeva il curatore è cancellato: sta rileggendo la tua fonte.
   *[other] Ciò che sapeva il curatore è cancellato: sta rileggendo le tue { $sources } fonti.
}
settings-deleted-notice = La vecchia libreria è nel Cestino. Questa è nuova.

## Claude (MCP)

settings-group-agents = Agenti
settings-agents-desc = Un client MCP come Claude Code o Claude Desktop può cercare nelle tue fonti e leggere il brief di un progetto mentre Trama è aperta. Legge soltanto: non modifica mai la libreria.
settings-agents-read = Lascia leggere questa libreria agli agenti
settings-agents-read-desc = { $platform ->
    [windows] Spento finché non lo accendi. Trama risponde solo agli agenti su questo computer, con una connessione privata che non passa mai dalla rete, e solo mentre è aperta.
   *[other] Spento finché non lo accendi. Trama risponde solo agli agenti su questo Mac, con una connessione privata che non passa mai dalla rete, e solo mentre è aperta.
}
settings-group-agents-add = Aggiungi Trama a un client
settings-agents-add-desc = { $platform ->
    [windows] Esegui questa riga in un terminale per aggiungere Trama a Claude Code. Gli altri client MCP usano lo stesso percorso come comando da avviare.
   *[other] Esegui questa riga nel Terminale per aggiungere Trama a Claude Code. Gli altri client MCP usano lo stesso percorso come comando da avviare.
}
settings-agents-line = Riga che aggiunge Trama a Claude Code
settings-agents-copy = Copia
settings-agents-copied = { $platform ->
    [windows] Copiata. Incollala in un terminale.
   *[other] Copiata. Incollala nel Terminale.
}
settings-agents-copy-failed = Non è stato possibile copiare la riga. Selezionala e copiala a mano.
settings-agents-library-named = La riga indica questa libreria, perché il server non la troverebbe da solo.
settings-agents-no-server = Questa build di Trama non ha trama-mcp accanto. Compilalo con cargo build -p trama-mcp, oppure usa l'app creata da npm run bundle.

## Errori, per codice

settings-error-internal = Qualcosa è andato storto. Riprova.
settings-error-storage = Trama non è riuscita a leggere o salvare le impostazioni nella libreria.
settings-error-invalid-setting = Questo valore non può essere salvato.
settings-error-model-check-running = Una prova di questo compito è già in corso.
settings-error-audio-deletion-unconfirmed = Prima conferma che l'audio che hai già può essere cancellato.
settings-error-config-write = { $platform ->
    [windows] Trama non è riuscita a salvare le impostazioni su questo computer.
   *[other] Trama non è riuscita a salvare le impostazioni su questo Mac.
}
settings-error-name-required = Dai un nome al provider.
settings-error-url-scheme = L'indirizzo deve iniziare con https:// (o http:// per un server locale).
settings-error-url-invalid = Questo non è un indirizzo valido.
settings-error-url-insecure = { $platform ->
    [windows] Il semplice http:// funziona solo per server su questo computer o sulla rete locale. Usa https://.
   *[other] Il semplice http:// funziona solo per server su questo Mac o sulla rete locale. Usa https://.
}
settings-error-unsupported-language = Questa lingua non è disponibile.
settings-error-unknown-appearance = Questo aspetto non è disponibile.
settings-error-invalid-shortcut = Usa un tasto con almeno { $keySuper }, { $keyAlt } o { $keyControl }, per esempio { $keyExample }.
settings-error-shortcut-reserved = { $platform ->
    [windows] Windows o Trama usano già questa scorciatoia. Scegline un'altra, per esempio con { $keyAlt } o { $keyControl }.
   *[other] macOS o Trama usano già questa scorciatoia. Scegline un'altra, per esempio con { $keyAlt } o { $keyControl }.
}
settings-error-shortcut-taken = Trama non riesce ad ascoltare questa scorciatoia: forse la usa un'altra app. Scegline un'altra.
settings-error-login-item-failed = { $platform ->
    [windows] Non è stato possibile cambiare l'apertura all'accesso. Riprova o controlla Impostazioni › App › Avvio.
   *[other] Non è stato possibile cambiare l'apertura all'accesso. Riprova o controlla Impostazioni di Sistema › Generali › Elementi login.
}
settings-error-local-api-failed = Trama non è riuscita ad aprire la connessione che usano gli agenti, quindi l'impostazione resta spenta. Riprova; se continua a non riuscire, esci da Trama e riaprila.
settings-error-library-not-absolute = Scegli una cartella su un disco.
settings-error-library-not-a-folder = Questa non è una cartella.
settings-error-library-folder-not-empty = Questa cartella contiene altri file. Scegli una cartella vuota o una che contiene già una libreria di Trama.
settings-error-library-synced = Questa cartella è sincronizzata da iCloud Drive o da un altro servizio cloud, che può danneggiare una libreria aperta. Scegline una fuori.
settings-error-library-not-writable = Trama non può scrivere in questa cartella. Scegline una che hai il permesso di modificare.
settings-error-library-recording = Si sta registrando una riunione: ferma la registrazione, poi riprova.
settings-error-library-transcribing = Si sta trascrivendo una riunione: aspetta che finisca o annullala, poi riprova.
settings-error-library-other-files = La cartella della libreria contiene anche altri file, che finirebbero nel Cestino con lei. Spostali altrove, poi riprova.
settings-error-trash-failed = Non è stato possibile spostare la libreria nel Cestino. Non è stato cancellato niente.
settings-error-trash-failed-closed = Non è stato possibile spostare la libreria nel Cestino, e non è stato cancellato niente, ma non è stato possibile riaprirla. Esci da Trama e riaprilo.
settings-error-library-is-link = La cartella della libreria è un collegamento a un'altra cartella: nel Cestino finirebbe solo il collegamento, e la libreria resterebbe dov'è. Scegli la cartella vera con Cambia…, poi riprova.
settings-error-library-put-back = Non è stato possibile creare una libreria nuova, quindi la vecchia è stata rimessa al suo posto. Non è stato cancellato niente.
settings-error-library-put-back-closed = Non è stato possibile creare una libreria nuova, quindi la vecchia è stata rimessa al suo posto, e non è stato cancellato niente, ma non è stato possibile riaprirla. Esci da Trama e riaprilo.
settings-error-library-not-recreated = La libreria è nel Cestino, ma non è stato possibile crearne una nuova. Esci da Trama; per tenere la vecchia libreria, ripristinala dal Cestino prima di riaprire Trama.
settings-error-backup-running = Trama sta già facendo il backup della libreria. Aspetta che finisca, poi riprova.
settings-error-backup-damaged = Il backup non ha superato il controllo, quindi è stato cancellato. I backup precedenti sono rimasti com'erano. Riprova.
settings-error-backup-failed = Trama non è riuscita a scrivere il backup. Controlla che sul disco ci sia spazio libero, poi riprova.
settings-error-export-running = Trama sta già esportando la libreria. Aspetta che finisca.
settings-error-export-failed = Trama non è riuscita a scrivere l'esportazione e non ha lasciato niente a metà. Controlla che sul disco ci sia spazio libero e che tu possa scrivere in quella cartella, poi riprova.
settings-error-export-inside-library = Scegli una cartella fuori dalla libreria: un'esportazione non può stare al suo interno.
settings-error-export-destination = Trama non può scrivere in quella cartella. Scegline un'altra.
settings-error-restore-not-found = Quella copia non è più nella cartella dei backup. Non è cambiato niente.
settings-error-restore-damaged = Quella copia non ha superato il controllo, quindi non è stata ripristinata. Non è cambiato niente. Prova una copia precedente.
settings-error-restore-other-library = Quella copia è di un'altra libreria, quindi non è stata ripristinata. Non è cambiato niente.
settings-error-restore-newer = Quella copia è stata fatta da una versione più recente di Trama. Aggiorna Trama per ripristinarla. Non è cambiato niente.
settings-error-restore-job-running = Trama sta lavorando sulla libreria: una trascrizione, un riassunto o il curatore. Aspetta che finisca, poi riprova.
settings-error-restore-unknown-library = Trama non riesce a capire di quale libreria sia il file danneggiato, quindi non può sapere quali copie sono sue. Non è cambiato niente.
settings-error-restore-failed = Trama non è riuscita a ripristinare la copia. La libreria è com'era.
settings-error-restore-failed-closed = Trama non è riuscita a riaprire la libreria. Esci da Trama e riaprilo: non si è perso niente, e la libreria com'era è conservata accanto ai backup.
settings-error-model-not-enough-space = Non c'è abbastanza spazio libero sul disco per il modello.
settings-error-model-network = Il download si è interrotto. Controlla la connessione e riprendilo.
settings-error-model-http-status = Il server del download ha rifiutato la richiesta. Riprova più tardi.
settings-error-model-size-mismatch = Un file scaricato ha la dimensione sbagliata. Scaricalo di nuovo.
settings-error-model-checksum-mismatch = Un file scaricato è danneggiato. Scaricalo di nuovo.
settings-error-model-cancelled = Il download è stato interrotto.
settings-error-model-io = Trama non è riuscita a scrivere i file del modello.
settings-error-model-panicked = Il download si è fermato per un errore di Trama.
settings-error-capture-no-input-device = Nessun microfono collegato.
settings-error-capture-device-open-failed = L'elenco dei microfoni non si può leggere ora.

## Problemi trovati all'avvio ($path: la cartella o il file; $openLibrary: la libreria aperta al
## suo posto; $found, $supported: versioni dello schema; $backup: il nome del backup più recente,
## o none; $backupsDir: la cartella dei backup)

settings-notice-settings-reset = Non è stato possibile leggere il file delle impostazioni, quindi sono in uso quelle predefinite. Il file danneggiato è conservato accanto come settings.json.corrupt.
settings-notice-settings-unreadable = Non è stato possibile leggere il file delle impostazioni, quindi sono in uso quelle predefinite. Le modifiche non vengono salvate, per non sovrascrivere il file: controlla { $path }.
settings-notice-library-unavailable = Trama non è riuscita ad aprire la tua libreria in { $path }: il suo disco non è collegato, oppure Trama non può leggere o scrivere in quella cartella. Le riunioni che registri ora vanno nella libreria predefinita, in { $openLibrary }. Collega il disco o controlla i permessi della cartella, poi riavvia Trama.
settings-notice-library-failed = Non è stato possibile aprire nessuna libreria in { $path }, quindi non si può registrare. Controlla che il disco sia collegato e che tu possa scriverci, poi riavvia Trama.
settings-notice-library-newer = La libreria in { $path } è stata salvata da una versione più recente di Trama (versione della libreria { $found }; questa versione legge fino alla { $supported }). Non è stata aperta, e nessun’altra libreria è stata aperta al suo posto. Aggiorna Trama, poi riaprila.
settings-notice-library-locked = La libreria in { $path } è aperta in un’altra Trama. Qui non è stata aperta, e nessun’altra libreria è stata aperta al suo posto. Chiudi l’altra Trama, poi riavvia questa.
settings-notice-library-backup-failed = La libreria in { $path } va aggiornata, e prima Trama ne fa una copia in { $backupsDir }. La copia non è stata scritta, quindi la libreria è rimasta com’era e non è aperta. Libera spazio sul disco o controlla di poter scrivere in quella cartella, poi riavvia Trama.
settings-notice-library-damaged = { $backup ->
    [none] La libreria in { $path } è danneggiata: Trama non l’ha aperta e non vi ha cambiato nulla. In { $backupsDir } non c’è nessun backup da ripristinare. Non eliminare la cartella: fanne una copia prima di provare qualsiasi altra cosa.
   *[other] La libreria in { $path } è danneggiata: Trama non l’ha aperta e non vi ha cambiato nulla. Ripristina il backup più recente, { $backup }, che trovi in { $backupsDir }: Trama conserva i file danneggiati, così come sono, accanto ai backup.
}
