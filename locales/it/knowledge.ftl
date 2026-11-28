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

## Brief (Markdown copiato per un assistente)

brief-aliases = Chiamato anche: { $aliases }
brief-due = entro il { $date }
brief-meeting = meeting
brief-note = nota
