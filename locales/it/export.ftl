# I file Markdown di un'esportazione (#388): un meeting, una nota, la pagina di un progetto
# e quella di una persona, salvati uno alla volta o nell'esportazione della libreria. Li
# scrive il core: sono i titoli e le parole dentro i file, non l'interfaccia.

export-date = Data
export-duration = Durata
export-projects = Progetti
export-people = Persone
export-role = Ruolo
export-also-called = Chiamato anche
export-archived = Progetto archiviato.
export-summary = Riassunto
export-key-points = Punti chiave
export-from-meeting = Ricavato da questo meeting
export-from-note = Ricavato da questa nota
export-from-document = Ricavato da questo documento
export-transcript = Trascrizione
export-no-transcript = Ancora nessuna trascrizione.
export-text = Testo
export-original = File originale
export-overview = Panoramica
export-description = Descrizione
export-decisions = Decisioni
export-requirements = Requisiti
export-actions = Azioni
export-questions = Domande aperte
export-less-certain = Meno certi (citati, non confermati)
export-mentions = Dove viene citata
export-sources = Fonti
export-you = Tu
export-due = entro il { $date }
export-decided = decisa il { $date }
# La pagina di un PDF in cui si trova una citazione.
export-page = p. { $page }
export-owner = responsabile: { $name }
export-item-kind = { $kind ->
    [decision] Decisione
    [action] Azione
    [requirement] Requisito
   *[openQuestion] Domanda aperta
}
export-item-state = { $state ->
    [open] aperta
    [done] fatta
    [dropped] abbandonata
    [active] in vigore
    [replaced] sostituita
   *[answered] risolta
}
export-source-kind = { $kind ->
    [meeting] meeting
    [document] documento
   *[note] nota
}
export-untitled-meeting = Meeting del { $date }
export-untitled-note = Nota senza titolo
