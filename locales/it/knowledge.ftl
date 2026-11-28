# Progetti e persone: le pagine della conoscenza della fase 2 (frontend).

nav-projects = Progetti
person-me = Tu

## Elenco dei progetti

projects-title = Progetti
projects-desc = Creati e tenuti aggiornati dal curatore a partire dalle tue fonti.
projects-empty-title = Ancora nessun progetto
projects-empty-body = Il curatore propone un progetto quando le tue fonti ne parlano. Quando lo confermi, compare qui e nella barra laterale.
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
project-copy-brief = Copia brief per Claude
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
people-empty-body = Il curatore aggiunge le persone citate nei meeting e nelle note. Compaiono qui, con le loro azioni e dove sono state citate.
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

## Azioni

action-open = aperta
action-dropped = abbandonata
action-closed-by-you = chiusa da te
action-closed-by-curator = chiusa dal curatore
action-due = entro il { $date }

## Citazioni

# Un numero dopo una frase; { $hint } dice la fonte e cosa apre.
cite-label = Citazione { $n }: { $hint }
cite-opens-at = { $source } · apre al minuto { $at }
cite-opens-passage = { $source } · apre il passaggio citato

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
action-menu = Altro su questa azione
action-note = Nota per il curatore…
action-open-source = Apri la fonte
action-has-note = Ha una nota per il curatore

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
