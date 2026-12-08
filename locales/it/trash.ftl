## Il cestino (issue #115): spostare lì un meeting, una nota o un documento, ripristinarlo,
## eliminarlo definitivamente. $kind è `meeting`, `note` o `document`.

trash-move = Sposta nel cestino
trash-moved = { $kind ->
    [meeting] “{ $name }” spostato nel cestino
   *[note] “{ $name }” spostata nel cestino
}
trash-undo = Annulla
trash-restored = “{ $name }” è di nuovo nelle Fonti
trash-failed = { $kind ->
    [meeting] Non riesco a spostarlo nel cestino ({ $code }).
   *[note] Non riesco a spostarla nel cestino ({ $code }).
}
trash-restore-failed = { $kind ->
    [meeting] Non riesco a ripristinarlo ({ $code }).
   *[note] Non riesco a ripristinarla ({ $code }).
}
# Un meeting che registra o viene trascritto non può andare nel cestino.
trash-refused-recording = Un meeting non può andare nel cestino mentre registra. Ferma prima la registrazione.
trash-refused-transcribing = Un meeting non può andare nel cestino mentre viene trascritto. Aspetta che finisca, o annulla la trascrizione.
trash-blocked-recording = Ferma prima la registrazione
trash-blocked-transcribing = Aspetta la trascrizione

# Il menu "…" di un meeting o di una nota, e il menu contestuale di una riga in Fonti.
source-menu = Altre azioni
source-menu-open = Apri

# ⌘K, nella pagina di un meeting o di una nota.
command-trash-meeting = Sposta questo meeting nel cestino
command-trash-note = Sposta questa nota nel cestino
command-trash-document = Sposta questo documento nel cestino

# Il filtro Cestino di Fonti.
sources-filter-trash = Cestino
sources-trash-label = Fonti nel cestino
# $days: quanti giorni una fonte resta nel cestino, come dice il core.
sources-trash-note = { $days ->
    [one] Le fonti restano nel cestino 1 giorno, poi vengono eliminate definitivamente. Intanto ciò che solo loro sostenevano è nascosto da progetti e persone, e torna se le ripristini.
   *[other] Le fonti restano nel cestino { $days } giorni, poi vengono eliminate definitivamente. Intanto ciò che solo loro sostenevano è nascosto da progetti e persone, e torna se le ripristini.
}
# La stessa nota quando i giorni non si sanno (ancora in lettura, o la lettura non è riuscita).
sources-trash-note-unknown = Le fonti restano nel cestino per un periodo, poi vengono eliminate definitivamente. Intanto ciò che solo loro sostenevano è nascosto da progetti e persone, e torna se le ripristini.
sources-trash-empty = Il cestino è vuoto.
sources-trash-failed = Non riesco a leggere il cestino.
sources-trash-retry = Riprova
sources-trash-column-moved = SPOSTATA
sources-trash-column-goes = ELIMINATA DEFINITIVAMENTE
trash-goes-in = { $days ->
    [0] oggi
    [one] tra 1 giorno
   *[other] tra { $days } giorni
}
trash-row-label = { $name }, spostata { $when }, eliminata definitivamente { $goes }
trash-restore = Ripristina
trash-restore-label = Ripristina “{ $name }”
trash-delete = Elimina definitivamente
trash-delete-label = Elimina definitivamente “{ $name }”
trash-delete-title = Eliminare definitivamente “{ $name }”?
trash-delete-body = { $kind ->
    [meeting] Il meeting, la sua trascrizione e il suo audio vengono eliminati adesso, con ciò che solo lui sosteneva in progetti e persone.
    [document] Il documento, il suo testo e la copia del suo file vengono eliminati adesso, con ciò che solo lui sosteneva in progetti e persone.
   *[note] La nota e tutte le sue versioni vengono eliminate adesso, con ciò che solo lei sosteneva in progetti e persone.
} Non si può annullare.
trash-delete-confirm = Elimina definitivamente
trash-deleted = { $kind ->
    [meeting] “{ $name }” eliminato definitivamente
   *[note] “{ $name }” eliminata definitivamente
}
trash-delete-failed = { $kind ->
    [meeting] Non riesco a eliminarlo ({ $code }).
   *[note] Non riesco a eliminarla ({ $code }).
}

# La cronologia di una pagina: una modifica del curatore perché una fonte ha cambiato stato.
history-reason-sourceTrashed = fonte nel cestino
history-reason-sourceRestored = fonte ripristinata
history-reason-sourcePurged = fonte eliminata definitivamente
history-reason-sourceEdited = fonte modificata
history-reason-with-source = { $reason }: { $source }
