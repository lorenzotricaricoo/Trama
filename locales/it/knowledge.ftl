# Progetti e persone: le pagine della conoscenza della fase 2 (frontend).

nav-projects = Progetti
# Non è stato possibile leggere i progetti della barra laterale: la riga li rilegge.
nav-projects-failed = Non riesco a leggere i progetti. Riprova.
person-me = Tu
# Accanto al nome dell'utente nell'elenco delle persone.
person-you-tag = tu

## Elenco dei progetti

projects-title = Progetti
projects-desc = Creati e tenuti aggiornati dal curatore a partire dalle tue fonti.
projects-empty-title = Ancora nessun progetto
projects-empty-body = Il curatore propone un progetto quando le tue fonti ne parlano. Quando lo confermi, compare qui e nella barra laterale.
projects-load-failed = Non riesco a leggere i progetti.
projects-reload-failed = Non riesco a rileggere i progetti: questo elenco potrebbe non essere aggiornato.
# Sotto un numero, nella scheda di un progetto.
projects-stat-decisions = { $count ->
    [one] decisione
   *[other] decisioni
}
projects-stat-open-actions = { $count ->
    [one] azione aperta
   *[other] azioni aperte
}
projects-stat-sources = { $count ->
    [one] fonte
   *[other] fonti
}
project-archived = Archiviato

## Pagina del progetto

project-title = Progetto
project-kicker = Progetto · creato il { $created } · aggiornato il { $updated }
project-name-label = Nome del progetto
project-history = Cronologia
project-copy-brief = Copia brief
project-more = Altre azioni
project-rename = Rinomina
project-merge = Unisci a un altro progetto…
project-overview = Panoramica
# Sotto la panoramica scritta dal curatore.
project-overview-meta = scritta dal curatore da { $sources ->
    [one] 1 fonte
   *[other] { $sources } fonti
} · aggiornata il { $date }
project-overview-hint = un clic su un numero apre la fonte al minuto o al passaggio citato
overview-updating = in aggiornamento con le ultime fonti
overview-versions = { $count ->
    [one] 1 versione
   *[other] { $count } versioni
}
# Perché un progetto o una persona non ha ancora una panoramica.
overview-no-model = Nessuna panoramica per ora: scegli un modello per Pagine in Impostazioni › Provider e modelli e il curatore ne scrive una, con una citazione per ogni affermazione.
overview-writing = Il curatore sta scrivendo la panoramica dalle ultime fonti.
overview-empty-project = Nessuna panoramica per ora: il curatore la scrive quando le fonti del progetto contengono decisioni, requisiti o azioni.
overview-empty-person = Nessuna panoramica per ora: il curatore la scrive quando le fonti citano questa persona o le assegnano azioni.
# La cronologia delle versioni di una panoramica.
# Una pagina con tutte le fonti perse conserva le versioni precedenti.
overview-nothing-left = Per ora non resta nulla da dire: ciò da cui era nata la panoramica non c'è più. Il curatore ne scrive una nuova quando arrivano altre fonti.
overview-versions-title = Versioni della panoramica di { $name }
overview-versions-heading = Versioni della panoramica
overview-versions-list = Versioni
overview-version = Versione { $number }
overview-version-current = attuale
overview-version-statements = { $count ->
    [one] 1 affermazione
   *[other] { $count } affermazioni
}
overview-version-written = scritta da { $model } · { $date }
overview-version-gone = Tutte le fonti citate da questa versione sono nel cestino.
overview-version-empty = Quando è stata scritta questa versione non restava nulla da dire.
overview-versions-failed = Non riesco a leggere le versioni. Riprova.
overview-versions-close = Chiudi
project-decisions = Decisioni
project-no-decisions = Nessuna decisione registrata.
project-requirements = Requisiti
project-no-requirements = Nessun requisito registrato.
project-actions = Azioni
project-actions-count = { $open ->
    [one] 1 aperta
   *[other] { $open } aperte
} · { $closed ->
    [one] 1 chiusa
   *[other] { $closed } chiuse
}
project-no-actions = Nessuna azione per ora.
# I filtri delle azioni di un progetto (#356).
project-actions-filter = Mostra azioni
project-actions-filter-all = Tutte
project-actions-filter-mine = Mie
project-actions-filter-overdue = In ritardo
project-actions-owner = Responsabile
project-actions-owner-any = Tutti i responsabili
# Accanto ai filtri quando uno restringe la lista: quante azioni mostra, su tutte.
project-actions-shown = { $shown ->
    [one] 1 azione
   *[other] { $shown } azioni
} su { $total }
# Un filtro che non tiene nessuna azione.
project-actions-none-mine = Qui non c'è niente a tuo nome.
project-actions-none-overdue = Niente in ritardo.
project-actions-none-owner = Qui non c'è niente a nome di { $name }.
project-questions = Domande aperte
project-question-since = dal { $date }
project-aside = Persone, fonti e timeline
project-notes = Note per il curatore
project-note-taken = il curatore ne tiene conto
project-note-by-you = da te · { $date }
project-people = Persone
project-no-people = Ancora nessuno citato.
project-sources = Fonti
project-no-sources = Ancora nessuna fonte.
project-timeline = Timeline
project-timeline-decided = deciso: { $text }
project-timeline-created = progetto creato
project-load-failed-title = Non riesco ad aprire questo progetto
project-load-failed-body = Forse è stato rimosso. Le sue fonti sono ancora in Fonti.
project-load-failed-error = Non è stato possibile leggerlo adesso. Le sue fonti sono ancora in Fonti.
project-load-failed-retry = Riprova

## Elementi meno certi (ADR 0010): quello che il curatore ha registrato sotto la sua
## soglia, piegato sotto gli elementi certi di una lista.

# La riga piegata sotto gli elementi certi di una lista.
less-certain-more = { $count ->
    [one] Un altro, meno certo
   *[other] Altri { $count }, meno certi
}
# La riga piegata di una lista senza elementi certi.
less-certain-only = { $count ->
    [one] 1 meno certo
   *[other] { $count } meno certi
}
# La riga una volta aperta, sopra gli elementi meno certi.
less-certain-open = { $count ->
    [one] Meno certo · 1
   *[other] Meno certi · { $count }
}
# Accanto a un risultato della ricerca meno certo.
less-certain-hint = meno certo
# Accanto al conteggio degli elementi certi (una scheda, un riquadro, l'intestazione
# della Home), quando la lista ne ha anche di meno certi (#336). Mai mostrato per zero.
# Femminile: decisioni, azioni, domande.
less-certain-count = { $count ->
    [one] +1 meno certa
   *[other] +{ $count } meno certe
}
# Lo stesso per il conteggio dei requisiti (maschile).
less-certain-count-requirements = { $count ->
    [one] +1 meno certo
   *[other] +{ $count } meno certi
}

## Modificare un progetto

project-style-title = Icona e colore · { $name }
project-style-open = Cambia icona e colore di { $name }
project-style-icon = Icona
project-style-color = Colore
project-icon-globe = Mondo
project-icon-cloud = Cloud
project-icon-handshake = Stretta di mano
project-icon-rocket = Razzo
project-icon-compass = Bussola
project-icon-cube = Cubo
project-icon-lightning = Fulmine
project-icon-flask = Ampolla
project-icon-shield = Scudo
project-icon-chart = Grafico
project-icon-book = Libro
project-icon-puzzle = Puzzle
project-color-coral = Corallo
project-color-azure = Azzurro
project-color-violet = Viola
project-color-green = Verde
project-color-amber = Ambra
project-color-pink = Rosa
project-renamed = Progetto rinominato «{ $name }»
project-restyled = Icona e colore di «{ $name }» cambiati
project-merged = «{ $name }» unito a «{ $into }»
project-edit-failed = La modifica non è stata salvata. Riprova.
project-merge-title = Unisci «{ $name }» a un altro progetto
project-merge-body = Decisioni, azioni e fonti passano al progetto che scegli, e «{ $name }» diventa uno dei suoi altri nomi. Puoi annullare.
project-merge-into = A
project-brief-copied = Brief di { $name } copiato: incollalo in Claude
project-brief-failed = Non riesco a copiare il brief.
merge-choose = Scegli…
merge-confirm = Unisci

## Persone

nav-people = Persone
people-title = Persone
people-desc = Chi compare nelle tue fonti, con quello che vi siete detti.
people-list = Persone
people-empty-title = Ancora nessuno
people-load-failed = Non riesco a leggere le persone.
people-reload-failed = Non riesco a rileggere le persone: questo elenco potrebbe non essere aggiornato.
people-empty-body = Il curatore aggiunge le persone citate nei meeting, nelle note e nei documenti. Compaiono qui, con le loro azioni e dove sono state citate.
person-name-label = Nome della persona
person-aliases = Chiamata anche { $aliases }
# Un numero sopra ogni etichetta, nell'intestazione di una persona.
person-stat-meetings = { $count ->
    [one] meeting insieme
   *[other] meeting insieme
}
person-stat-open-actions = { $count ->
    [one] azione aperta
   *[other] azioni aperte
}
person-projects = Progetti
person-no-projects = Ancora in nessun progetto.
person-actions = Azioni
person-actions-count = { $open ->
    [one] 1 aperta
   *[other] { $open } aperte
}
person-no-actions = Nessuna azione a suo nome.
person-mentions = Menzioni recenti
person-no-mentions = Ancora nessuna citazione la nomina.
# Il link di una menzione: dove apre.
person-mention-open-at = Apri { $source } a { $at }
person-mention-open-passage = Apri il passaggio in { $source }
person-mention-passage = passaggio
person-rename = Rinomina
person-add-alias = Aggiungi un altro nome…
person-merge = Unisci a un'altra persona…
person-renamed = Rinominata «{ $name }»
person-alias-added = «{ $alias }» aggiunto ai nomi di { $name }
person-merged = «{ $name }» unita a «{ $into }»
person-edit-failed = La modifica non è stata salvata. Riprova.
person-alias-title = Un altro nome per { $name }
person-alias-body = Un nome di battesimo, un soprannome o un'altra grafia: il curatore riconoscerà { $name } così nelle prossime fonti.
person-alias-field = Nome
person-alias-confirm = Aggiungi
person-merge-title = Unisci «{ $name }» a un'altra persona
person-merge-body = Azioni e menzioni passano alla persona che scegli, e «{ $name }» diventa uno dei suoi altri nomi. Puoi annullare.
person-merge-into = A
person-load-failed-title = Non riesco ad aprire questa persona
person-load-failed-body = Potrebbe essere stata unita a un'altra o rimossa.
person-load-failed-error = Non è stato possibile leggerla adesso.

## Azioni

action-open = aperta
action-dropped = abbandonata
action-closed-by-you = chiusa da te
action-closed-by-curator = chiusa dal curatore
action-due = entro il { $date }
# Un'azione aperta oltre la scadenza, e una che scade oggi (#356).
action-overdue = In ritardo · { $date }
action-due-today = Scade oggi
# La riga che piega le azioni chiuse di una lista (#356), e la stessa riga aperta.
actions-closed = { $count ->
    [one] 1 chiusa
   *[other] { $count } chiuse
}
actions-closed-open = { $count ->
    [one] Chiusa · 1
   *[other] Chiuse · { $count }
}

## La schermata Azioni: le azioni di tutti i progetti (#377)

nav-actions = Azioni
# La voce della barra laterale con le azioni in ritardo dell'utente, per VoiceOver: "Azioni, 2 in ritardo".
nav-count-overdue = { $label }, { $count } in ritardo
actions-title = Azioni
actions-desc = Cosa c'è da fare nei tuoi progetti, per scadenza.
actions-whose = Di chi sono le azioni
actions-mine = Le mie
actions-everyone = Di tutti
# I gruppi delle azioni aperte, per scadenza.
actions-group-overdue = In ritardo
actions-group-week = Questa settimana
actions-group-later = Più avanti
actions-group-none = Senza data
actions-load-failed = Non riesco a leggere le azioni.
actions-reload-failed = Non riesco a rileggere le azioni: questo elenco potrebbe non essere aggiornato.
actions-closed-failed = Non riesco a leggere le azioni chiuse.
actions-empty-mine-title = Niente a tuo nome
actions-empty-mine-body = Il curatore mette un'azione a tuo nome quando in un meeting si dice che te ne occupi tu.
# Le mie, prima che l'utente dica chi è nel profilo.
actions-empty-me-body = Il curatore mette un'azione a tuo nome quando in un meeting si dice che te ne occupi tu. Digli chi sei, così ti riconosce.
actions-empty-me-profile = Apri il profilo
actions-empty-everyone-title = Nessuna azione aperta
actions-empty-everyone-body = Il curatore aggiunge un'azione quando un meeting o una nota dice che qualcuno farà qualcosa.
# La finestra di *Nota per il curatore* nel menu «…» di questa schermata.
actions-note-title = Nota per il curatore
actions-note-body = Sull'azione «{ $text }». Il curatore ne tiene conto da ora, e finisce nella cronologia come «da te».

## Citazioni

# Un numero dopo una frase; { $hint } dice la fonte e cosa apre.
cite-label = Citazione { $n }: { $hint }
cite-opens-at = { $source } · apre al minuto { $at }
cite-opens-passage = { $source } · apre il passaggio citato
cite-opens-page = { $source } · apre il passaggio citato, pagina { $page }
# La pagina di un PDF in cui si trova una citazione, in breve.
cite-page = p. { $page }

## Modifiche

change-undo = Annulla
change-undone = Modifica annullata
change-undo-failed = Non riesco ad annullare la modifica.
change-redo = Ripristina
change-redone = Modifica ripristinata
change-redo-failed = Non riesco a ripristinare la modifica.

## Cronologia (il pannello di una pagina progetto o persona)

history-title = Cronologia
history-close = Chiudi la cronologia
# Sotto il titolo: la pagina, quante modifiche, quante tue.
history-subtitle = { $name } · { $count ->
    [one] 1 modifica
   *[other] { $count } modifiche
} · { $mine ->
    [one] 1 tua
   *[other] { $mine } tue
}
history-filter = Mostra
history-filter-all = Tutte
history-filter-curator = Del curatore
history-filter-mine = Tue
history-today = Oggi
history-yesterday = Ieri
history-undone = annullata
history-by-curator = curatore
history-by-you = da te
history-by-you-doubt = da te · rispondendo a un dubbio
history-open-source = Apri { $source }
history-open-source-at = Apri { $source } al minuto { $at }
history-passage = passaggio
history-undo = Annulla
history-redo = Ripristina
history-undo-label = Annulla: { $what }
history-redo-label = Ripristina: { $what }
history-empty-title = Niente qui
history-empty-body = Nessuna modifica con questo filtro.
history-footer = Annullare toglie la modifica dalla pagina e il curatore non la rifà. Anche l'annullamento resta qui: si può ripristinare.
history-load-failed = Non riesco a leggere la cronologia.
# Il tipo di modifica, nel chip di una riga.
history-tag-added = { $kind ->
    [decision] Nuova decisione
    [action] Nuova azione
    [requirement] Nuovo requisito
    [openQuestion] Nuova domanda aperta
   *[other] Aggiunta
}
history-tag-updated = { $kind ->
    [decision] Decisione modificata
    [action] Azione modificata
    [requirement] Requisito modificato
    [openQuestion] Domanda modificata
   *[other] Modifica
}
history-tag-removed = { $kind ->
    [decision] Decisione tolta
    [action] Azione tolta
    [requirement] Requisito tolto
    [openQuestion] Domanda tolta
   *[other] Tolta
}
history-tag-closed = Azione chiusa
history-tag-reopened = Azione riaperta
history-tag-project-created = Progetto creato
history-tag-project-renamed = Progetto rinominato
history-tag-project-changed = Progetto modificato
history-tag-person-added = Persona aggiunta
history-tag-person-changed = Persona modificata
history-tag-merged = Unione
history-tag-assigned = Fonte aggiunta
history-tag-unassigned = Fonte tolta
history-tag-note = Nota per il curatore
history-tag-note-edited = Nota modificata
history-tag-note-removed = Nota rimossa
# Il nome di un campo, prima del valore vecchio e di quello nuovo.
history-field-text = Testo
history-field-state = Stato
history-field-owner = Responsabile
history-field-project = Progetto
history-field-dueOn = Scadenza
history-field-decidedOn = Decisa il
history-field-name = Nome
history-field-role = Ruolo
history-field-description = Descrizione
history-field-icon = Icona
history-field-color = Colore
history-field-aliases = Altri nomi
history-field-mergedInto = Unito a
history-field-replacedBy = Sostituita da
history-field-closedBy = Chiusa da
history-none = nessuno
history-state-open = aperta
history-state-done = fatta
history-state-dropped = abbandonata
history-state-active = in vigore
history-state-replaced = sostituita
history-state-answered = risolta
history-closed-by-user = te
history-closed-by-curator = il curatore
history-note-about = su: { $text }

## Azioni su una voce

action-close = Segna come chiusa
action-reopen = Riapri l'azione
action-closed-notice = Azione chiusa da te
action-reopened-notice = Azione riaperta
action-edit-failed = L'azione non è stata modificata. Riprova.
# La casella di un'azione, per i lettori di schermo.
action-check-label = Chiusa: { $text }
# Il pulsante "…" di un'azione, per i lettori di schermo.
action-menu = Altro su “{ $text }”
action-menu-untitled = Altro su questa azione
action-note = Nota per il curatore…
action-open-source = Apri la fonte
action-has-note = Ha una nota per il curatore

## Correggere una voce a mano (#386)

item-edit-text = Modifica il testo
item-edit-owner = Responsabile…
item-edit-due = Scadenza…
item-edit-project = Sposta in un progetto…
item-edit-cancel = Annulla
# Il campo del testo di una voce, al posto del testo, per i lettori di schermo.
item-text-label = Testo della voce
item-text-hint = Invio salva, Esc annulla.
item-text-edited = Testo modificato
item-owner-title = Di chi è “{ $text }”?
item-owner-search = Cerca tra le persone
item-owner-list = Persone
item-owner-none = Nessuno
item-owner-failed = Non riesco a leggere le persone ora.
item-owner-set = Ora è di { $name }
item-owner-cleared = Non è più di nessuno
item-due-title = Scadenza di “{ $text }”
item-due-label = Scadenza
item-due-none = Nessuna data
item-due-save = Salva la data
item-due-set = Entro il { $date }
item-due-cleared = Senza scadenza
item-project-title = Sposta “{ $text }” in…
item-project-search = Cerca tra i progetti
item-project-list = Progetti
item-project-none = Nessun progetto
item-project-failed = Non riesco a leggere i progetti ora.
item-project-moved = Spostata in { $name }
item-project-cleared = Tolta dal suo progetto
item-edit-failed = La voce non è stata modificata. Riprova.
item-edit-empty-text = Il testo non può essere vuoto.
item-edit-invalid-date = Quella data non esiste.
item-edit-project-archived = Quel progetto è archiviato: ripristinalo prima.
item-edit-project-gone = Quel progetto non c'è più.
item-edit-person-gone = Quella persona non c'è più.
item-edit-gone = Questa voce non c'è più.

## Note per il curatore

note-write = Nota per il curatore
note-write-short = Scrivi
note-composer-target = Per il curatore, su
note-composer-whole-page = Scrivi su tutta la pagina
note-placeholder-project = Cosa deve sapere il curatore su { $name }? Una correzione, un nome, un po' di contesto…
note-placeholder-person = Cosa deve sapere il curatore su { $name }? Un ruolo, un soprannome, con chi lavora…
note-placeholder-item = Cosa deve sapere il curatore su questa voce? È sbagliata, è già fatta, è di qualcun altro…
note-hint = Ne tiene conto da ora, in ogni fonte che tocca { $scope }. Finisce nella cronologia come «da te».
note-label = Nota per il curatore
note-scope-item = questa voce
note-cancel = Annulla
note-save = Salva la nota
note-save-edit = Salva la modifica
note-edit = Modifica
note-remove = Rimuovi
note-edit-label = Modifica la nota: { $text }
note-remove-label = Rimuovi la nota: { $text }
note-saved = Nota per il curatore salvata
note-edited = Nota modificata
note-removed = Nota rimossa
note-failed = La nota non è stata salvata. Riprova.
note-empty = Il contrario di un dubbio: qui sei tu a dire qualcosa al curatore. Una correzione, un soprannome, un contesto che non può sapere.
note-item-chip = { $kind ->
    [decision] Decisione
    [action] Azione
    [requirement] Requisito
    [openQuestion] Domanda
   *[other] Voce
} · { $text }

## Brief (Markdown copiato per un assistente)

brief-aliases = Chiamato anche: { $aliases }
brief-due = entro il { $date }
brief-meeting = meeting
brief-note = nota
brief-document = documento
# La sezione del brief con gli elementi meno certi.
brief-less-certain = Meno certi (citati, non confermati)

## Dubbi: la coda di revisione, una carta alla volta

nav-doubts = Dubbi
# Una voce della barra laterale con un numero, per VoiceOver: "Dubbi, 3 in attesa".
nav-count = { $label }, { $count } in attesa
doubts-title = Dubbi
doubts-desc = Una carta alla volta: a destra accetti la proposta del curatore, a sinistra salti.
doubts-progress-label = Avanzamento
doubts-progress = { $current } di { $total }
doubts-progress-done = { $done } su { $total } risolti
# Il ruolo della carta in cima, per VoiceOver.
doubts-card = dubbio { $current } di { $total }
doubts-source = Fonte:
doubts-source-none = Chiesto dal curatore
doubts-source-meeting = { $when } · { $minutes } min
doubts-source-note = { $when } · nota
doubts-open-passage = Apri { $source } al passaggio
doubts-why = Perché ho un dubbio
doubts-proposal = la mia proposta
doubts-new-project-kind = Nuovo progetto proposto dal curatore
doubts-project-no-description = Nessuna descrizione
doubts-project-kept = Resta
doubts-stale-quiet = { $days ->
    [one] Nessuno la cita da un giorno
   *[other] Nessuno la cita da { $days } giorni
}
doubts-stamp-skip = Salta
doubts-skip = Salta per ora
doubts-undo = Annulla
doubts-hint = Trascina o premi
doubts-accept = Accetta la proposta
doubts-empty-title = Tutto in ordine
doubts-empty-body = Il curatore non ha altre domande. Ogni risposta è nella cronologia e si può annullare.
doubts-paused-title = Per ora è tutto
doubts-paused-body = { $count ->
    [one] Hai saltato 1 dubbio: resta qui finché non decidi.
   *[other] Hai saltato { $count } dubbi: restano qui finché non decidi.
} Le altre risposte sono già nella cronologia.
doubts-review = { $count ->
    [one] Riprendi il dubbio saltato
   *[other] Riprendi i { $count } saltati
}
doubts-undo-last = Annulla l’ultima scelta
doubts-announce-answered = Risposto: { $answer }
doubts-announce-skipped = Saltato per ora
doubts-announce-undone = Scelta annullata: la carta è tornata
doubts-failed = Non riesco a salvare la risposta. Riprova.
doubts-load-failed = Non riesco a leggere i dubbi.
doubts-relist-failed = Non riesco a rileggere i dubbi: queste schede potrebbero non essere aggiornate.

## Le domande. $text e $other sono frasi, nomi o azioni come li ha letti il curatore.

doubt-q-generic = Il curatore non è sicuro di questo cambiamento.
doubt-q-new-project = Creo il progetto «{ $name }»?
doubt-q-assignment = Questa fonte appartiene a «{ $project }»?
doubt-q-same-person = «{ $name }» e «{ $other }» sono la stessa persona?
doubt-q-same-person-many = «{ $name }» è una persona che conosci già?
doubt-q-item = Aggiungo { $kind ->
    [action] l’azione
    [requirement] il requisito
    [openQuestion] la domanda aperta
   *[decision] la decisione
} «{ $text }»?
doubt-q-item-update = «{ $text }» aggiorna «{ $other }»?
doubt-q-close-action = L’azione «{ $text }» è fatta?
doubt-q-replace = «{ $text }» sostituisce «{ $other }»?
doubt-q-same-project = «{ $name }» e «{ $other }» sono lo stesso progetto?
doubt-q-stale-action = «{ $text }» è ancora aperta?

## Le risposte

doubt-a-create = Sì, crea il progetto
doubt-a-yes-but = Sì, ma cambio nome o aspetto…
doubt-a-not-project = No, non è un progetto
doubt-a-assign = Sì, è di { $project }
doubt-a-not-assign = No, è di un altro
doubt-a-merge = Sì, unisci le due schede
doubt-a-two-people = No, sono due persone
doubt-a-is-person = Sì, è { $name }
doubt-a-new-person = No, è una persona nuova
doubt-a-add = Sì, aggiungi
doubt-a-skip-item = No, lascia stare
doubt-a-update = Sì, aggiorna
doubt-a-keep-both-items = No, è una cosa nuova
doubt-a-close = Sì, chiudila
doubt-a-keep-open = No, è ancora aperta
doubt-a-replace = Sì, vale la nuova
doubt-a-keep-both = No, tienile entrambe
doubt-a-merge-project = Sì, uniscilo a «{ $name }»
doubt-a-two-projects = No, sono due progetti
doubt-a-still-open = Sì, è ancora aperta
doubt-a-done = No, è fatta
doubt-a-dropped = No, è stata abbandonata

## «Sì, ma…»: il nuovo progetto con un altro nome, icona o colore

doubts-edit-title = Sì, ma così
doubts-edit-group = Nuovo progetto con nome, icona e colore
doubts-edit-name = Nome del progetto
doubts-edit-back = Indietro
doubts-edit-hint = Si cambiano anche dopo, dalla barra laterale
doubts-edit-create = Crea «{ $name }»
doubts-edit-unnamed = senza nome

## Un’altra persona o un altro progetto rispetto a quelli proposti: la scelta dentro la carta

doubt-a-someone-else = È un’altra persona…
doubt-a-other-project = Un altro progetto…
doubts-pick-person-title = Chi è «{ $name }»?
doubts-pick-person-note = «{ $name }» resta come altro nome della persona che scegli, così le prossime fonti la ritrovano.
doubts-pick-project-title = Quale progetto è «{ $name }»?
doubts-pick-project-note = «{ $name }» confluisce nel progetto che scegli e ne resta un altro nome.
doubts-pick-projects-title = A quali progetti appartiene questa fonte?
doubts-pick-projects-note = Una fonte può appartenere a più progetti.
doubts-pick-search-people = Cerca una persona
doubts-pick-search-projects = Cerca un progetto
doubts-pick-list-people = Persone
doubts-pick-list-projects = Progetti
doubts-pick-create-person = Aggiungi «{ $name }» come nuova persona
doubts-pick-create-project = Crea il progetto «{ $name }»
doubts-pick-empty-people = Non ci sono ancora altre persone. Scrivi un nome per aggiungerne una.
doubts-pick-empty-projects = Non ci sono ancora altri progetti. Scrivi un nome per crearne uno.
doubts-pick-no-match = Nessun risultato per «{ $query }».
doubts-pick-failed-people = Non riesco a leggere le persone.
doubts-pick-failed-projects = Non riesco a leggere i progetti.
doubts-pick-answer-failed = Non riesco a salvare questa risposta. La tua scelta è ancora qui: riprova.
doubts-pick-chosen = Scelti
doubts-pick-unchoose = Togli { $name }
doubts-pick-hint-single = ↑↓ per spostarti, ↵ per scegliere
doubts-pick-hint-multiple = ↵ per spuntarne uno o più
doubts-pick-assign = { $count ->
    [0] Scegli un progetto
    [one] Assegna a 1 progetto
   *[other] Assegna a { $count } progetti
}
doubts-pick-is = È { $name }
doubts-pick-merge-into = Unisci a «{ $name }»
doubts-pick-name-taken = «{ $name }» è già un nome nella libreria: sceglilo dall’elenco.
doubts-pick-archived = «{ $name }» è un progetto archiviato: per sceglierlo, toglilo prima dall’archivio.
doubts-pick-create-instead = Al posto di «{ $name }»: si crea un solo nuovo progetto per volta.
doubts-changed = Nel frattempo questo dubbio è cambiato: l’ho riletto.

## Il lavoro del curatore su una fonte (pagine del meeting e della nota)

item-kind = { $kind ->
    [decision] Decisione
    [action] Azione
    [requirement] Requisito
   *[openQuestion] Domanda aperta
}
source-curator-aside = Il lavoro del curatore
source-extracted = Ricavato dal curatore
source-curator-read-failed = Non riesco a leggere quello che ha estratto il curatore.
source-curator-none = Il curatore non l’ha ancora letto.
source-curator-queued = Il curatore lo leggerà a breve.
source-curator-running = Il curatore lo sta leggendo…
source-curator-waiting-model = In attesa di un modello: scegli quello del curatore in Impostazioni › Provider e modelli.
source-curator-paused = In pausa finché il budget mensile non lo consente.
source-curator-stale = Il curatore ha letto una versione precedente: legge questa quando le modifiche si fermano.
source-curator-failed = Il curatore non è riuscito a leggere questa fonte. Riprova; se il problema si ripete, controlla il suo modello in Impostazioni › Provider e modelli.
# Perché la lettura del curatore non è riuscita, accanto al pulsante che lo risolve (#353).
failure-curator-no-model = Non hai scelto un modello per il curatore: sceglilo in Provider e modelli.
failure-curator-provider = Il provider ha rifiutato la richiesta del curatore. Controlla la chiave e il modello in Provider e modelli, poi riprova.
failure-curator-budget = Il budget di questo mese è esaurito, quindi il curatore si è fermato qui. Alza il budget per farglielo leggere subito.
# L'utente ha annullato la lettura del curatore di questa fonte; accanto c'è Riprova.
source-curator-cancelled = Lettura del curatore annullata.
source-curator-empty = Niente da ricavare qui.
source-curator-none-note = Ancora niente: il curatore legge una nota quando la lasci riposare qualche minuto.
source-curator-stale-note = Questo viene da una versione precedente della nota: il curatore legge quella nuova quando la lasci riposare.
note-curator-show = Mostra il lavoro del curatore
note-curator-hide = Nascondi il lavoro del curatore
note-passage-gone = Questo passaggio non è più nella nota.
source-open-passage = Apri il passaggio «{ $quote }»
source-links = Collegato a
source-links-projects = Progetti
source-links-people = Persone
source-links-no-projects = Ancora nessun progetto.
source-links-no-people = Nessuno citato.
source-project-add = Aggiungi a un progetto
source-project-unlink = Togli da { $name }
source-project-linked = Aggiunto a { $name }.
source-project-unlinked = Tolto da { $name }.
source-project-failed = Non riesco a cambiare i progetti adesso.

## Chiedi (#432)

ask-title = Chiedi
ask-desc = Una domanda sui tuoi meeting, sulle tue note e sui tuoi documenti; la risposta dice dove è stato detto.
ask-new = Nuova domanda
ask-hint = Chiedi cosa è stato deciso, chi fa cosa o cosa ha detto un meeting: la risposta indica dove è stato detto.
ask-question = Domanda
ask-placeholder = Chiedi dei tuoi meeting, delle tue note e dei tuoi documenti…
ask-placeholder-more = Chiedi ancora…
ask-send = Invia
ask-scope = Dove cercare
ask-scope-everything = Tutto
ask-scope-locked = Le domande di una conversazione restano nel suo ambito. Fai una nuova domanda per cercare altrove.
ask-note = Risponde solo con ciò che è nelle tue fonti. Un numero apre il meeting al minuto, o la nota o il documento al passaggio.
ask-waiting = Cerco nei tuoi meeting, nelle tue note e nei tuoi documenti…
ask-cancel = Annulla
ask-retry = Riprova
ask-open-settings = Apri Impostazioni
# L'ultima domanda è stata annullata, ma la sua chiamata al modello non è ancora finita.
ask-running = L’ultima domanda si sta ancora fermando. Riprova tra un momento.
ask-left-out = { $count ->
    [one] 1 affermazione tolta: non trovata nelle tue fonti.
   *[other] { $count } affermazioni tolte: non trovate nelle tue fonti.
}
ask-no-citation = { $count ->
    [one] Nessuna risposta: la sua unica affermazione non indicava nulla delle tue fonti, quindi è stata tolta.
   *[other] Nessuna risposta: nessuna delle sue { $count } affermazioni indicava le tue fonti, quindi sono state tolte.
}
ask-not-said = I tuoi meeting, le tue note e i tuoi documenti non lo dicono.
ask-nothing-found = Niente nei tuoi meeting, nelle tue note e nei tuoi documenti corrisponde a questa domanda, quindi nessun modello è stato interpellato. Prova con altre parole.
ask-nothing-close = Niente nei tuoi meeting, nelle tue note e nei tuoi documenti è vicino a questa domanda, quindi il modello delle risposte non è stato interpellato.
ask-answer-gone = Le fonti di questa risposta sono state eliminate.
ask-sources = Fonti
ask-kind-meeting = Meeting
ask-kind-note = Nota
ask-kind-document = Documento
# Ciò che è stato detto in una citazione, tra virgolette.
ask-quote = «{ $text }»
ask-conversations = Conversazioni
ask-conversations-none = Le tue domande restano qui.
# $date: quando è stata fatta l'ultima domanda; $scope: "Tutto" o il nome di un progetto; $count: le sue domande.
ask-conversation-meta = { $date } · { $count ->
    [one] { $scope }
   *[other] { $count } domande
}
ask-delete = Elimina «{ $title }»
ask-delete-title = Eliminare questa conversazione?
ask-delete-body = Le sue domande e risposte vengono eliminate per sempre. I tuoi meeting, le tue note e i tuoi documenti restano come sono.
ask-delete-confirm = Elimina
ask-delete-failed = Non riesco a eliminare la conversazione. Riprova.
ask-read-failed = Non riesco a leggere questa conversazione.
ask-list-failed = Non riesco a leggere le conversazioni.
ask-blocked-empty-title = Ancora niente da chiedere
ask-blocked-empty-body = Registra un meeting, scrivi una nota o importa un documento: Chiedi risponde da lì.
ask-blocked-no-provider-title = Chiedi ha bisogno di un modello
ask-blocked-no-provider-body = Aggiungi un provider in Impostazioni › Provider e modelli, poi scegli il modello per Risposte. La domanda e i passaggi trovati vengono mandati a lui.
ask-blocked-no-model-title = Scegli un modello per le risposte
ask-blocked-no-model-body = In Impostazioni › Provider e modelli, scegli il modello per Risposte. La domanda e i passaggi trovati vengono mandati a lui.
