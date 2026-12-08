# Interfaccia dell'app desktop (frontend).

-brand = Trama

# Un messaggio che nomina qualcosa di un sistema (il Mac, il Cestino, il Portachiavi) sceglie
# su `$platform`: `macos`, `windows` o `linux`. Il ramo predefinito, `*[other]`, è il testo del
# Mac, quindi il Mac si legge come sempre; `[windows]` è la dicitura di Windows. Si ramifica
# il messaggio intero, non pezzi.

## Barra laterale

sidebar-label = Barra laterale
sidebar-collapse = Chiudi la barra laterale
sidebar-expand = Apri la barra laterale
nav-label = Principale
nav-home = Home
nav-ask = Chiedi
nav-sources = Fonti
nav-settings = Impostazioni
record-meeting = Registra meeting
record-stop-meeting = Ferma la registrazione
# Pulsante della barra laterale durante la registrazione.
record-in-progress-short = In corso · { $clock }
record-show-panel = Mostra la finestra di registrazione

## Finestra di registrazione

record-panel-label = Finestra di registrazione
record-in-progress = Registrazione in corso
# Segue la scorciatoia che avvia e ferma una registrazione.
record-stop-hint = per fermare
record-track-me = Io
record-track-others = Altri
record-note-placeholder = Scrivi un appunto: si aggancia al minuto
record-note-label = Appunto
record-notes-label = Appunti
record-note-failed = Appunto non salvato: il testo è tornato nel campo, riprova.
# Un appunto già preso. $at è il suo momento nella registrazione, come lo mostra il timer (01:05).
record-note-edit = Modifica l'appunto al minuto { $at }
record-note-delete = Elimina l'appunto al minuto { $at }
record-note-edit-field = Appunto al minuto { $at }
# Nel campo di un appunto in modifica, quando è vuoto: un appunto vuoto non si salva.
record-note-edit-empty = Esc lascia il testo com'era
record-note-save = Salva la modifica
record-note-cancel = Annulla la modifica
record-note-edit-failed = Modifica non salvata: il testo è ancora qui, riprova.
record-note-delete-failed = Appunto non eliminato, riprova.
# Fino allo stop della registrazione.
record-note-deleted = Appunto al minuto { $at } eliminato
record-note-undo = Annulla
record-note-undo-failed = Appunto non ripristinato, riprova.
record-reduce = Riduci
record-expand = Espandi
record-stop = Stop
record-stopping = Chiudo…
record-notice-microphone-silent = Nessun suono dal microfono: controlla che sia acceso e non silenziato.
record-notice-system-audio-silent = { $platform ->
    [windows] Nessun audio dagli altri: controlla che la chiamata usi l'uscita audio predefinita in Impostazioni › Sistema › Audio.
   *[other] Nessun audio dagli altri: controlla il permesso «Registrazione audio di sistema» in Impostazioni di sistema.
}
record-notice-interrupted = Dispositivo audio perso: riprovo a collegarlo, la registrazione continua.
record-notice-frames-dropped = { $platform ->
    [windows] Il computer è sotto sforzo: qualche istante di audio potrebbe mancare.
   *[other] Il Mac è sotto sforzo: qualche istante di audio potrebbe mancare.
}
record-notice-write-failed = Non riesco a scrivere l'audio: il disco potrebbe essere pieno.
record-notice-track-size-limit = La registrazione ha raggiunto la durata massima di una traccia.
# Il pannello dopo che la registrazione si è fermata da sola. $clock è il tempo registrato, come 12:34.
record-failed-title = Registrazione interrotta
record-failed-capture = Qualcosa è andato storto nel salvare l'audio, quindi la registrazione si è fermata a { $clock }.
record-failed-generic = Qualcosa è andato storto ({ $code }), quindi la registrazione si è fermata a { $clock }.
record-failed-saved = Tutto quello che è stato registrato fino a quel momento è salvato, e il meeting è in trascrizione.
record-failed-kept = Tutto quello che è stato registrato fino a quel momento è conservato: puoi trascriverlo dalla pagina del meeting.
record-failed-again = Per continuare, avvia una nuova registrazione.
record-close = Chiudi

## Errori della registrazione

record-error-microphone-denied = { $platform ->
    [windows] { -brand } non può usare il microfono: attiva «Consenti alle app desktop di accedere al microfono» in Impostazioni › Privacy e sicurezza › Microfono.
   *[other] { -brand } non può usare il microfono: consentilo in Impostazioni di sistema → Privacy e sicurezza → Microfono.
}
record-error-microphone-restricted = { $platform ->
    [windows] Il microfono è bloccato da un criterio di questo computer.
   *[other] Il microfono è bloccato da un criterio di questo Mac.
}
record-error-no-input-device = Nessun microfono collegato.
record-error-device-open-failed = Non riesco ad aprire il dispositivo audio. Ricollegalo e riprova.
record-error-open-settings = Apri Impostazioni
record-error-system-audio-denied = { $platform ->
    [windows] { -brand } non può registrare l'audio degli altri: non è stato possibile aprire l'uscita audio.
   *[other] { -brand } non può registrare l'audio degli altri: consenti «Registrazione audio di sistema» in Impostazioni di sistema → Privacy e sicurezza.
}
record-error-system-audio-unavailable = { $platform ->
    [windows] Non riesco a registrare l'audio del computer: nessuna uscita audio disponibile.
   *[other] Non riesco a registrare l'audio del Mac: nessuna uscita audio disponibile.
}
record-error-write-failed = Non riesco a scrivere l'audio: il disco potrebbe essere pieno.
record-error-track-size-limit = La registrazione ha superato la durata massima di una traccia.
record-error-storage-failed = Non riesco a salvare il meeting nella libreria.
record-error-already-recording = Una registrazione è già in corso.
record-error-capture-failed = Non è stato possibile avviare la registrazione. Riprova.
record-error-stopped-at-start = La registrazione si è fermata appena avviata: la finestra di registrazione dice cosa è stato salvato.
record-error-generic = La registrazione non è riuscita ({ $code }).

## Il pannello che l'icona apre, nell'area di notifica di Windows e nella barra dei menu di macOS. Il pulsante per registrare, Nuova nota, cosa sta facendo un meeting in elaborazione, gli ultimi meeting e Impostazioni usano i messaggi dell'app.

# Il nome del pannello: lo legge uno screen reader, ed è il titolo della sua finestra.
tray-panel-label = Menu rapido di { -brand }
# Sopra i meeting in trascrizione o in riassunto.
tray-panel-processing = In elaborazione
# Un meeting la cui trascrizione o il cui riassunto non è riuscito e aspetta un nuovo tentativo.
tray-panel-retrying = Nuovo tentativo più tardi
tray-panel-open = Apri { -brand }
tray-panel-quit = Esci da { -brand }

## Barra in alto e avvisi

back = Indietro
forward = Avanti
# The window's own buttons, drawn by the app on Windows. They say what Windows says.
window-minimize = Riduci a icona
window-maximize = Ingrandisci
# Back to the size the window had before it was maximized.
window-restore = Ripristina giù
window-close = Chiudi
notice-close = Chiudi
job-transcribe = Trascrizione
job-summarize = Riassunto
job-delete_audio = Eliminazione dell'audio
job-curate = Il curatore sta leggendo
job-maintain = Il curatore sta riordinando
job-write_page = Il curatore sta scrivendo una pagina
job-embed = Indicizzazione della libreria
job-queued = In attesa
# Le fonti del curatore aspettano il suo modello (Impostazioni › Provider e modelli).
job-waiting-curator-model = Curatore in pausa: nessun modello scelto
# Il pulsante della barra in alto quando non c'è niente in corso ma qualcosa non è riuscito (anche prima di un riavvio); apre l'elenco.
job-failed-count = { $count ->
    [one] Un'elaborazione non è riuscita
   *[other] { $count } elaborazioni non sono riuscite
}
# L'elenco che apre il pulsante: ciò che è in corso, in coda e non riuscito.
job-pop-title = Elaborazioni in background
# Il curatore legge le fonti registrate prima di lui, dalla più vecchia (lette o abbandonate, sul totale).
job-backlog = Lettura delle fonti precedenti: { $done } di { $total }
# Non è stato possibile leggere i progressi sulle fonti precedenti; un pulsante li rilegge.
job-backlog-failed = Non riesco a leggere i progressi del curatore.
# Lo stesso, in pausa fino al mese prossimo o finché il budget non viene alzato (Impostazioni › Provider e modelli › Consumi e budget).
job-backlog-paused-budget = Budget raggiunto: fonti precedenti in pausa a { $done } di { $total }
# Altre elaborazioni in corso oltre a quella mostrata.
job-more = +{ $count }

## Annullare un'elaborazione (#200)

# Il pulsante che ferma un'elaborazione in coda o in corso, dove è mostrata.
job-cancel-label = Annulla
# Il pulsante che rimette in coda un'elaborazione annullata, al posto di Annulla.
job-retry-label = Riprova
# Accanto ad Annulla quando l'elaborazione non si è potuta annullare; il pulsante resta per riprovare.
job-cancel-failed = Annullamento non riuscito.
# Accanto a Riprova quando l'elaborazione non si è potuta rimettere in coda.
job-retry-failed = Nuovo tentativo non riuscito.
# Pulsanti accanto a un errore che aprono la sezione delle Impostazioni dove si risolve (#353).
failure-fix-providers = Apri Provider e modelli
failure-fix-transcription-model = Scarica il modello
failure-fix-budget = Alza il budget
# Il codice tecnico di un errore, discreto sotto il messaggio.
failure-code = Codice: { $code }
# La pagina di un meeting, dopo che la trascrizione è stata annullata.
job-cancelled-transcribe = Trascrizione annullata
# La pagina di un meeting, dopo che il riassunto è stato annullato.
job-cancelled-summarize = Riassunto annullato
# Sotto "Trascrizione annullata": l'audio della registrazione c'è ancora, per trascriverlo.
meeting-cancelled-audio-kept = L'audio della registrazione è salvato.
# L'elenco delle elaborazioni che l'utente può fermare, nella Home e nelle Impostazioni.
activity-title = Attività
activity-empty = Nessuna elaborazione in corso.
activity-load-failed = Non è stato possibile leggere le elaborazioni in corso.
# Un'elaborazione che aspetta il suo turno.
activity-queued = In coda
# Un'elaborazione in corso di cui non si conosce ancora l'avanzamento.
activity-running = In corso
# La pagina di una persona ancora senza nome (l'utente).
activity-page-untitled = Pagina senza titolo
# Che cosa fa ogni elaborazione, prima del nome di ciò su cui lavora ("Trascrizione · Revisione del design").
activity-task-transcribe = Trascrizione
activity-task-summarize = Riassunto
activity-task-curate = Lettura del curatore
activity-task-write_page = Scrittura della pagina
activity-task-delete_audio = Eliminazione dell'audio
activity-task-maintain = Riordino del curatore
activity-task-embed = Indicizzazione della libreria
# Le elaborazioni non riuscite (anche prima di un riavvio), nell'elenco del pulsante in alto; ognuna con Riprova.
activity-failed-title = Non riuscite
activity-failed = Non riuscita

## Barra dei comandi

command-open = Comandi
command-bar-label = Barra dei comandi
command-input = Cerca o scrivi un comando
command-group-navigate = Vai a
command-group-actions = Azioni
# Apre la schermata Azioni sulle proprie (#377).
command-my-actions = Le mie azioni
command-group-projects = Progetti
command-group-people = Persone
command-group-items = Ricavato dal curatore
command-group-sources = Nelle fonti
command-empty-title = Nessun risultato
command-empty-body = Prova con il nome di un progetto, di una persona o di un meeting.
command-search-failed-all = Non riesco a cercare.
command-search-failed = Non riesco a cercare dappertutto: potrebbero mancare dei risultati.
# Sopra i risultati quando niente conteneva tutte le parole e la ricerca ha accettato anche solo alcune.
command-some-words = Risultati per alcune delle parole cercate.
# Accanto a un progetto trovato dalla ricerca.
command-hint-project = Progetto
# Sotto un progetto o una persona trovati con un altro nome.
command-also-called = detto anche { $name }
command-item-decision = Decisione
command-item-action = Azione
command-item-requirement = Requisito
command-item-question = Domanda aperta
command-hint-move = per muoverti
command-hint-run = per eseguire
command-hint-close = per chiudere
# Etichetta del tasto Esc nei suggerimenti.
key-escape = esc

## Schermate

welcome-title = Benvenuto in { -brand }
home-empty-title = La tua panoramica parte da qui
home-load-failed = Non riesco a leggere la libreria.
home-load-failed-body = I tuoi meeting, le tue note e i tuoi documenti sono ancora lì. Riprova tra poco.
home-sources-failed = Non riesco a leggere le ultime fonti.
home-curator-failed = Non riesco a leggere quello che ha fatto il curatore.
home-empty-body = Qui compariranno gli ultimi meeting e le note recenti. Inizia registrando un meeting o scrivendo una nota.
sources-description = Meeting, note e documenti, tenuti così come li hai portati.
sources-empty-title = Qui arriva tutto quello che porti in { -brand }
sources-empty-body = Inizia registrando un meeting, scrivendo una nota o trascinando qui dei file Markdown, di testo, Word o PDF.
home-title = Panoramica
home-latest-meetings = Ultimi meeting
home-all-sources = Tutte le fonti
home-no-meetings = Ancora nessun meeting.
home-recent-notes = Note recenti
home-no-notes = Ancora nessuna nota.
home-sum-meetings = { $count ->
    [one] meeting questa settimana
   *[other] meeting questa settimana
}
home-sum-actions = { $count ->
    [one] azione aperta
   *[other] azioni aperte
}
home-sum-doubts = { $count ->
    [one] dubbio da sciogliere
   *[other] dubbi da sciogliere
}
# La fascia in cima alla Home (#387): quello che è in ritardo o scade questa settimana, la
# domanda del curatore che aspetta, il lavoro non riuscito. Solo quando ha qualcosa.
home-needs = Ti aspetta
home-needs-actions = Le mie azioni
# Sotto le azioni della fascia, le altre in scadenza: apre la schermata Azioni.
home-needs-more = { $count ->
    [one] e un’altra
   *[other] e altre { $count }
}
home-needs-doubt = { $count ->
    [one] Il curatore ha una domanda
   *[other] Il curatore ha { $count } domande
}
# Accanto, la fonte della prima domanda.
home-needs-doubt-source = su { $source }
# Sotto un meeting tra gli ultimi, cosa ci ha trovato il curatore.
home-meeting-decisions = { $count ->
    [one] 1 decisione
   *[other] { $count } decisioni
}
home-meeting-actions = { $count ->
    [one] 1 azione
   *[other] { $count } azioni
}
# Accanto ad Annulla su una modifica del curatore: apre dove l'ha letto.
home-change-source = Fonte
home-change-source-label = Apri dove l’ha letto il curatore: { $source }
home-doubts = Dubbi del curatore
home-doubts-waiting = { $count } in attesa
home-doubts-skipped = { $count ->
    [one] 1 saltato
   *[other] { $count } saltati
}
home-doubts-none = nessuno
home-doubts-more = { $count ->
    [one] Vedi le prove e l’altro dubbio →
   *[other] Vedi le prove e gli altri { $count } dubbi →
}
home-doubts-evidence = Vedi le prove →
home-doubts-done-title = Per ora è tutto
home-doubts-skipped-body = { $count ->
    [one] 1 dubbio saltato ti aspetta in Dubbi.
   *[other] { $count } dubbi saltati ti aspettano in Dubbi.
}
home-doubts-clear-title = Tutto in ordine
home-doubts-clear-body = Il curatore non ha altre domande.
home-doubt-answered = Risposto: { $answer }
home-changes = Modifiche del curatore
home-changes-meta = ogni modifica si può annullare
home-changes-empty-title = Nessuna modifica recente
home-changes-empty-body = Quando il curatore archivia qualcosa lo vedi qui.
# La riga piegata delle modifiche su elementi meno certi (ADR 0010): "modifiche" è
# femminile, a differenza degli elementi delle liste (less-certain-*).
home-less-certain-more = { $count ->
    [one] Un'altra, meno certa
   *[other] Altre { $count }, meno certe
}
# La riga piegata quando non c'è nessuna modifica certa.
home-less-certain-only = { $count ->
    [one] 1 meno certa
   *[other] { $count } meno certe
}
# La riga una volta aperta, sopra le modifiche meno certe.
home-less-certain-open = { $count ->
    [one] Meno certa · 1
   *[other] Meno certe · { $count }
}
# Sotto le modifiche meno certe, quando sono più di quelle elencate.
home-less-certain-listed = Mostrate le { $count } più recenti
home-active-projects = Progetti attivi
home-all-projects = Tutti
home-no-projects = Ancora nessun progetto: il curatore li propone in Dubbi.
home-project-news = { $count ->
    [one] 1 novità
   *[other] { $count } novità
}
home-recent-people = Persone recenti
home-all-people = Tutte
home-no-people = Ancora nessuno: il curatore elenca le persone citate nelle fonti.
sources-search = Cerca nelle fonti
sources-search-clear = Cancella la ricerca
sources-filter = Mostra
sources-filter-all = Tutte
sources-filter-meetings = Meeting
sources-filter-notes = Note
sources-filter-documents = Documenti
sources-filter-without-project = Senza progetto
sources-project-filter = Progetto
sources-project-any = Tutti i progetti
sources-count = { $count ->
    [one] 1 fonte
   *[other] { $count } fonti
}
sources-results = { $count ->
    [one] 1 risultato
   *[other] { $count } risultati
}
sources-results-label = Risultati della ricerca
sources-column-title = TITOLO
sources-column-projects = PROGETTI
sources-column-when = QUANDO
sources-column-length = DURATA
sources-none-of-kind = Ancora niente di questo tipo.
sources-load-failed = Non riesco a leggere le fonti.
sources-search-failed = Non riesco a cercare nelle fonti.
sources-more-failed = Non riesco a leggere altre fonti.
sources-none-without-project = Ogni fonte appartiene a un progetto.
sources-none-in-project = Niente di questo tipo in questo progetto.
# Nella colonna dei progetti, per una fonte che non ne ha.
sources-no-project = nessun progetto
# Altri progetti oltre a quelli mostrati.
sources-projects-more = +{ $count }
sources-no-results = Nessun risultato per «{ $query }»
sources-no-results-body = Prova con un'altra parola o togli i filtri.
sources-reset = Azzera filtri
# Pulsante con il minuto accanto a un passaggio trovato in un meeting.
sources-open-at = Apri a { $time }: { $text }
# Prima di un passaggio trovato nel riassunto di un meeting o di una nota.
sources-hit-summary = Nel riassunto
# Sopra i risultati quando nessuna fonte conteneva tutte le parole e la ricerca ha accettato anche solo alcune.
sources-some-words = Nessuna fonte contiene tutte le parole: queste ne contengono alcune.
sources-more = Mostra altre
# Durata di un meeting negli elenchi.
source-duration = { $minutes } min
source-status-recording = In registrazione
source-status-processing = In elaborazione
source-status-failed = Non riuscito

## Notes

note-new = Nuova nota
note-title = Nota
note-editor-label = Testo della nota
note-placeholder = Inizia a scrivere. Il Markdown funziona: # per un titolo, - per un elenco.
# Shown next to the editor; notes save on their own.
note-status-idle = Salvataggio automatico
note-status-saving = Salvataggio…
note-status-saved = Salvata
note-status-error = Non ancora salvata: nuovo tentativo in corso.
note-untitled = Nota senza titolo
note-title-label = Titolo della nota
note-title-placeholder = Senza titolo
note-status-saved-at = Salvata alle { $time }
note-mode-label = Vista
note-mode-write = Scrivi
note-mode-split = Affiancato
note-mode-read = Anteprima
note-format-label = Formattazione
note-format-heading = Titolo
note-format-bold = Grassetto
note-format-italic = Corsivo
note-format-bullets = Elenco puntato
note-format-numbers = Elenco numerato
note-format-todo = Cosa da fare
note-format-quote = Citazione
note-format-code = Codice
note-format-link = Collegamento
note-preview-empty = Ancora niente da mostrare. Passa a Scrivi per iniziare.
note-stats = { $count ->
    [one] 1 parola
   *[other] { $count } parole
} · { $minutes } min di lettura
note-stats-empty = Ancora nessuna parola
note-front-matter = Proprietà
note-link-failed = Impossibile aprire questo collegamento.
note-load-failed-title = Impossibile aprire questa nota
note-load-failed-body = Potrebbe essere stata spostata nel cestino.
note-load-failed-error = Non è stato possibile leggerla adesso.

## Un documento (#433): il testo letto da un file scritto da altri, e il file.
document-title = Documento
document-title-label = Titolo del documento
document-title-failed = Il titolo non è stato salvato ({ $code }).
document-load-failed-title = Impossibile aprire questo documento
document-load-failed-body = Potrebbe essere stato spostato nel cestino.
document-load-failed-error = Non è stato possibile leggerlo adesso.
# $format: `docx` o `pdf`.
document-format = { $format ->
    [pdf] PDF
   *[docx] Documento Word
}
document-size-kb = { $size } KB
document-size-mb = { $size } MB
document-pages = { $count ->
    [one] 1 pagina
   *[other] { $count } pagine
}
document-open-original = Apri l’originale
document-original-failed = Impossibile aprire il file originale.
document-read-only = Il testo letto dal file. Qui non si può modificare.
document-text-label = Testo del documento
# $date: il giorno in cui il documento è stato importato.
document-imported = Importato il { $date }
document-passage-gone = Questo passaggio non è più nel documento.
# Il pulsante di una lettura non riuscita: legge di nuovo.
read-retry = Riprova
sources-list-label = Fonti
# Shown when quitting is cancelled because a note could not be saved.
quit-unsaved = Una nota non è ancora salvata, quindi { -brand } è rimasta aperta. Esci di nuovo entro 30 secondi per uscire comunque.

## Importazione di file Markdown e di testo come note

import-notes = Importa note…
import-dialog-title = Importa note e documenti
import-dialog-filter = File Markdown, di testo, Word e PDF
# Mostrato sopra la finestra mentre ci si trascinano sopra dei file.
import-drop-title = Rilascia per importare come note
import-drop-body = Ogni file Markdown o di testo diventa una nota, ogni file Word o PDF un documento. Anche le cartelle.
# $kind: `note` o `document`.
import-done-one = { $kind ->
    [document] Importato
   *[note] Importata
} “{ $title }”.
# $list: ciò che è arrivato, contato (import-count-*); $documents: quanti documenti.
import-done = { $documents ->
    [0] Importate
   *[other] Importati
} { $list }.
import-count-notes = { $count ->
    [one] 1 nota
   *[other] { $count } note
}
import-count-documents = { $count ->
    [one] 1 documento
   *[other] { $count } documenti
}
import-count-both = { $notes } e { $documents }
import-none = Nessuna nota importata.
# Alcuni nomi di file, poi quanti altri: “a.md, b.md e altri 3”.
import-files-more = { $names } e altri { $count }
import-skip-unsupported = { $count ->
    [one] { $files } non si può importare: { -brand } importa file Markdown, di testo, Word (.docx) e PDF.
   *[other] { $files } non si possono importare: { -brand } importa file Markdown, di testo, Word (.docx) e PDF.
}
import-skip-not_text = { $count ->
    [one] { $files } non è testo che { -brand } sa leggere (UTF-8 o UTF-16).
   *[other] { $files } non sono testo che { -brand } sa leggere (UTF-8 o UTF-16).
}
import-skip-too_large = { $count ->
    [one] { $files } supera { $limit }.
   *[other] { $files } superano { $limit }.
}
import-skip-document_too_large = { $count ->
    [one] { $files } supera { $limit }.
   *[other] { $files } superano { $limit }.
}
import-skip-too_long = { $count ->
    [one] { $files } ha più testo di quanto { -brand } legga in una volta.
   *[other] { $files } hanno più testo di quanto { -brand } legga in una volta.
}
import-skip-encrypted = { $count ->
    [one] { $files } è protetto da password: salvane una copia senza e importa quella.
   *[other] { $files } sono protetti da password: salvane una copia senza e importa quella.
}
import-skip-no_text = { $count ->
    [one] { $files } non contiene testo.
   *[other] { $files } non contengono testo.
}
import-skip-damaged = { $count ->
    [one] { $files } è danneggiato, o non è davvero un documento Word.
   *[other] { $files } sono danneggiati, o non sono davvero documenti Word.
}
import-skip-pdf_damaged = { $count ->
    [one] { $files } è danneggiato, o non è davvero un PDF.
   *[other] { $files } sono danneggiati, o non sono davvero dei PDF.
}
import-skip-pdf_no_text = { $count ->
    [one] { $files } non contiene testo leggibile, solo immagini di pagine.
   *[other] { $files } non contengono testo leggibile, solo immagini di pagine.
}
import-skip-pdf_no_ocr = { $count ->
    [one] { $files } è fatto di pagine scansionate, e questo computer non ha il riconoscimento del testo per leggerle.
   *[other] { $files } sono fatti di pagine scansionate, e questo computer non ha il riconoscimento del testo per leggerle.
}
import-skip-pdf_reader_failed = { $count ->
    [one] { $files } non si può leggere: la lettura si è interrotta a metà, il file potrebbe essere danneggiato.
   *[other] { $files } non si possono leggere: la lettura si è interrotta a metà, i file potrebbero essere danneggiati.
}
import-skip-pdf_timed_out = { $count ->
    [one] { $files } richiedeva troppo tempo per essere letto ed è stato escluso.
   *[other] { $files } richiedevano troppo tempo per essere letti e sono stati esclusi.
}
# Dopo l'avviso dell'importazione: un PDF importato con alcune pagine che sono solo immagini (scansioni).
import-empty-pages = { $count ->
    [one] Una pagina di “{ $title }” non ha testo leggibile: il resto è stato importato.
   *[other] { $count } pagine di “{ $title }” non hanno testo leggibile: il resto è stato importato.
}
import-ocr-pages = { $count ->
    [one] Una pagina di “{ $title }” è stata letta dalla sua immagine, quindi il testo può contenere errori.
   *[other] { $count } pagine di “{ $title }” sono state lette dalla loro immagine, quindi il testo può contenere errori.
}
import-skip-unreadable = { $count ->
    [one] { $files } non si può leggere.
   *[other] { $files } non si possono leggere.
}
import-skip-duplicate = { $count ->
    [one] { $files } è già in { -brand }.
   *[other] { $files } sono già in { -brand }.
}
import-skip-too_many = { $count ->
    [one] Un altro file è stato escluso: al massimo { $max } alla volta.
   *[other] Altri { $count } file sono stati esclusi: al massimo { $max } alla volta.
}
import-failed = Non è stato possibile importare le note ({ $code }).

## Meeting

meeting-title = Meeting
source-kind-meeting = Meeting
# Titolo di un meeting finché il riassunto non ne dà uno.
meeting-untitled = Meeting del { $date }
meeting-missing = Meeting non trovato
meeting-load-failed-title = Non riesco ad aprire questo meeting
meeting-load-failed-body = Qualcosa è andato storto durante la lettura.
meeting-reload-failed = Non riesco a rileggere il meeting.
meeting-minutes = { $count ->
    [one] 1 minuto
   *[other] { $count } minuti
}
meeting-recording = Registrazione in corso
meeting-show-panel = Mostra la finestra
meeting-queued = In attesa della trascrizione
meeting-transcribing = Trascrizione in corso
meeting-summarizing = Riassunto in corso
meeting-retry = Riprova
meeting-retry-failed = Non riesco a riprovare adesso.
meeting-summary = Riassunto
meeting-summary-none = Nessun riassunto.
meeting-summary-failed = Il riassunto non è riuscito: la trascrizione è comunque pronta.
# Perché il riassunto non è riuscito o è in attesa, accanto al pulsante che lo risolve (#353).
failure-summary-no-model = Non hai scelto un modello per i riassunti: sceglilo in Provider e modelli.
failure-summary-provider = Il provider ha rifiutato il riassunto. Controlla la chiave e il modello in Provider e modelli, poi riprova.
failure-summary-budget = Il budget di questo mese è esaurito, quindi il riassunto è in attesa. Alza il budget per scriverlo subito.
meeting-summary-generate = Genera riassunto
meeting-transcript = Trascrizione
meeting-transcript-pending = La trascrizione compare qui quando è pronta.
meeting-note = Appunto
meeting-title-label = Titolo del meeting
meeting-rename-failed = Non riesco a rinominare il meeting adesso.
meeting-copy-summary = Copia riassunto
meeting-summary-copied = Riassunto copiato.
meeting-copy-failed = Non riesco a copiare il riassunto.
# Salvare un meeting, una nota, la pagina di un progetto o di una persona come file Markdown (#388).
save-markdown = Salva come Markdown…
save-markdown-title = Salva come Markdown
save-markdown-filter = Markdown
save-markdown-saved = Salvato come { $name }.
save-markdown-failed = Non riesco a salvare il file. Controlla di poter scrivere in quella cartella, poi riprova.
meeting-summary-generated = generato · modificabile
meeting-summary-edited = modificato da te
meeting-edit = Modifica
meeting-save = Salva
meeting-cancel = Annulla
meeting-summary-body-label = Testo del riassunto
meeting-key-points = Punti chiave
meeting-key-point-label = Punto chiave { $n }
meeting-key-point-remove = Rimuovi il punto
meeting-key-point-add = Aggiungi un punto
meeting-summary-save-failed = Non riesco a salvare il riassunto adesso.
meeting-jump = Vai a { $time }
meeting-player = Audio del meeting
meeting-play = Riproduci
meeting-pause = Pausa
meeting-position = Posizione
meeting-audio-failed = Non riesco a riprodurre l'audio.
meeting-audio-deleted = audio non conservato · impostazione «{ $setting }»
meeting-audio-deleted-plain = audio non conservato
meeting-error-model-missing = Il modello di trascrizione non è scaricato: scaricalo e riprova.
meeting-error-no-audio = Il meeting non ha audio da trascrivere.
meeting-error-audio-missing = L'audio del meeting non c'è più.
meeting-error-audio-invalid = L'audio del meeting non si legge.
meeting-error-language-unsupported = La lingua del meeting non è supportata dal modello.
meeting-error-cancelled = Trascrizione annullata.
meeting-error-recording-interrupted = L'app si è chiusa durante la registrazione: l'audio potrebbe essere incompleto.
meeting-error-recording-interrupted-no-audio = L'app si è chiusa durante la registrazione, prima di salvare abbastanza audio da trascrivere.
# Su un meeting trascritto dopo una chiusura imprevista dell'app durante la registrazione.
meeting-recording-cut-short = La registrazione si è interrotta: è trascritto quello che è stato registrato fino a quel momento.
meeting-error-write-failed = La registrazione non è stata salvata per intero: il disco potrebbe essere pieno.
meeting-error-storage-failed = Non è stato possibile salvare la registrazione nella libreria. Il suo audio è conservato: riprova.
meeting-error-storage-failed-no-audio = Non è stato possibile salvare la registrazione nella libreria.
meeting-error-generic = La trascrizione non è riuscita.
