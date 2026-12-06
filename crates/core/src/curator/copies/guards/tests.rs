//! Each check on its own, on the pairs the review of #255 tried. A pair named "refused"
//! must stay two items.

use super::*;
use crate::curator::{Anchor, Evidence};

fn nobody() -> NameWords {
    NameWords::default()
}

/// The words of `stays` and `copy`, with the names their texts tell.
fn pair(stays: &str, copy: &str) -> (Said, Said) {
    let names = NameWords::of(Vec::<String>::new(), [stays, copy], Vec::<String>::new());
    (said(stays, &names), said(copy, &names))
}

fn item(text: &str) -> ProposedItem {
    ProposedItem {
        kind: ItemKind::Decision,
        text: text.into(),
        state: ItemKind::Decision.initial_state(),
        owner: None,
        due_on: None,
        decided_on: None,
        reason: None,
        supersedes: None,
        project: None,
        evidence: Evidence {
            quote: text.into(),
            anchor: Anchor::Segment(0),
            span: 0..10,
        },
        confidence: 0.9,
        verdict: None,
        also_said: Vec::new(),
        folded: Vec::new(),
        part: 0,
    }
}

#[test]
fn numbers_are_read_one_way_whatever_their_format() {
    for (text, expected) in [
        ("1.500", "1500"),
        ("1500", "1500"),
        ("1,500", "1500"),
        ("2,5", "2.5"),
        ("2.5", "2.5"),
        ("1.250.000", "1250000"),
        ("40k", "40k"),
        ("007", "7"),
        ("quaranta", "40"),
        ("quarantamila", "40000"),
        ("duemila", "2000"),
        ("thousand", "1000"),
        ("terza", "3rd"),
        ("second", "2nd"),
    ] {
        assert_eq!(number(text).as_deref(), Some(expected), "{text}");
    }
    for text in ["un", "una", "primo", "piano", "k40"] {
        assert_eq!(number(text), None, "{text}");
    }
}

#[test]
fn numbers_refuses_a_number_the_item_that_stays_does_not_say() {
    for (stays, copy) in [
        ("Budget campagna 40k", "Budget campagna 50k"),
        (
            "Budget della campagna di quarantamila euro",
            "Budget della campagna di cinquantamila euro",
        ),
        (
            "La seconda fase parte a settembre",
            "La terza fase parte a settembre",
        ),
        ("Il lancio è fissato al 12 maggio", "Lancio al 19 maggio"),
    ] {
        let (s, c) = pair(stays, copy);
        assert!(!numbers(&s, &c), "refused: {stays} / {copy}");
    }
    for (stays, copy) in [
        ("Budget di 1.500 euro", "Budget di 1500 euro"),
        ("Sconto del 2,5 per cento", "Sconto del 2.5 per cento"),
        ("Il lancio è fissato al 12 maggio", "Lancio a maggio"),
    ] {
        let (s, c) = pair(stays, copy);
        assert!(numbers(&s, &c), "folds: {stays} / {copy}");
    }
}

#[test]
fn numbers_keep_their_unit_and_must_be_the_same_when_both_say_some() {
    for (stays, copy) in [
        (
            "Sconto del 20% sul piano base",
            "Sconto di 20 euro sul piano base",
        ),
        ("Budget di €20 per persona", "Budget di $20 per persona"),
        (
            "Consegna del prototipo il 12/11",
            "Consegna del prototipo il 12/12",
        ),
        (
            "Budget di 40.000 per il 2027 e 30.000 per il 2026",
            "Budget 2027: 30.000",
        ),
    ] {
        let (s, c) = pair(stays, copy);
        assert!(!numbers(&s, &c), "refused: {stays} / {copy}");
    }
    for (stays, copy) in [
        ("Budget di €20 per persona", "Budget di 20 euro a persona"),
        ("Sconto del 20 per cento", "Sconto del 20%"),
        ("Il lancio è fissato al 12 maggio", "Lancio a maggio"),
    ] {
        let (s, c) = pair(stays, copy);
        assert!(numbers(&s, &c), "folds: {stays} / {copy}");
    }
}

#[test]
fn order_refuses_what_moves_the_other_way_round() {
    for (stays, copy) in [
        (
            "Spostare i test dallo staging alla produzione",
            "Spostare i test dalla produzione allo staging",
        ),
        (
            "Passare dal piano mensile al trimestrale",
            "Passare dal piano trimestrale al mensile",
        ),
    ] {
        let (s, c) = pair(stays, copy);
        assert!(!order(&s, &c), "refused: {stays} / {copy}");
    }
    // Without a movement the words may come in any order; with one, the word that moves
    // is not compared.
    for (stays, copy) in [
        (
            "Il report va mandato ogni lunedì",
            "Ogni lunedì mandare il report",
        ),
        ("Spostare la demo a venerdì", "La demo si sposta a venerdì"),
    ] {
        let (s, c) = pair(stays, copy);
        assert!(order(&s, &c), "folds: {stays} / {copy}");
    }
}

#[test]
fn order_refuses_names_and_numbers_said_the_other_way_round() {
    for (stays, copy) in [
        (
            "Migriamo i dati da Postgres a MySQL entro gennaio",
            "Migriamo i dati da MySQL a Postgres",
        ),
        ("Marco sostituisce Luca", "Luca sostituisce Marco"),
        (
            "Il turno passa da 8 a 10 ore",
            "Il turno passa da 10 a 8 ore",
        ),
    ] {
        let (s, c) = pair(stays, copy);
        assert!(!order(&s, &c), "refused: {stays} / {copy}");
    }
    for (stays, copy) in [
        (
            "Migriamo i dati da Postgres a MySQL entro gennaio",
            "Dati da Postgres a MySQL",
        ),
        // A name only one says is no order.
        ("Il pilota si fa a Milano e Roma", "Pilota a Milano"),
    ] {
        let (s, c) = pair(stays, copy);
        assert!(order(&s, &c), "folds: {stays} / {copy}");
    }
}

#[test]
fn time_refuses_a_copy_that_says_when_another_way() {
    for (stays, copy) in [
        (
            "La release esce entro venerdì",
            "La release esce venerdì prossimo",
        ),
        (
            "La release esce venerdì prossimo",
            "La release esce entro venerdì",
        ),
        (
            "Il rilascio è previsto a fine mese",
            "Il rilascio è previsto la settimana prossima",
        ),
        ("Il lancio è a maggio", "Il lancio slitta a giugno"),
        ("Ship it by Friday", "Ship it next Friday"),
        // Part of the words of time is another time: "by Friday" is not "on Friday".
        ("La release esce entro venerdì", "La release esce venerdì"),
        (
            "La release esce venerdì prossimo",
            "La release esce venerdì",
        ),
    ] {
        let (s, c) = pair(stays, copy);
        assert!(!time(&s, &c), "refused: {stays} / {copy}");
    }
    for (stays, copy) in [
        (
            "La release esce venerdì prossimo",
            "Release venerdì prossima",
        ),
        ("La release esce entro venerdì", "La release esce"),
    ] {
        let (s, c) = pair(stays, copy);
        assert!(time(&s, &c), "folds: {stays} / {copy}");
    }
}

#[test]
fn time_reads_units_of_time() {
    for (stays, copy) in [
        ("Rispondere entro 2 giorni", "Rispondere entro 2 ore"),
        ("Il pilota dura 2 settimane", "Il pilota dura 2 mesi"),
        ("Il pilota dura un anno", "Il pilota dura tre mesi"),
        ("Reply within 2 days", "Reply within 2 hours"),
        (
            "La manutenzione dura un'ora",
            "La manutenzione dura un giorno",
        ),
    ] {
        let (s, c) = pair(stays, copy);
        assert!(!time(&s, &c), "refused: {stays} / {copy}");
    }
    // One unit, singular or plural.
    for (one, other) in [
        ("Dura un mese", "Dura tre mesi"),
        ("Dura 1 day", "Dura 2 days"),
    ] {
        assert_eq!(
            said(one, &nobody()).time,
            said(other, &nobody()).time,
            "{one} / {other}"
        );
    }
    // "mesi" is "mese"; "ora" alone is now, not an hour.
    let (s, c) = pair("Il buddy dura tre mesi", "Buddy di tre mesi");
    assert!(time(&s, &c));
    let (s, c) = pair("Usiamo Postgres", "Ora usiamo Postgres");
    assert!(time(&s, &c));
    assert!(said("Ora usiamo Postgres", &nobody()).time.is_empty());
    assert_eq!(
        said("Dura 1 ora", &nobody()).time,
        ["ora".to_owned()].into()
    );
}

/// Words that say a time only near one, said alone on both sides, still tell two times
/// apart (#235, third review).
#[test]
fn time_refuses_two_relative_words_said_alone() {
    for (stays, copy) in [
        (
            "Fare la demo al prossimo sprint",
            "Fare la demo allo scorso sprint",
        ),
        ("Fix it in the next release", "Fix it in the last release"),
        (
            "Chiudere i ticket a fine sprint",
            "Chiudere i ticket a inizio sprint",
        ),
    ] {
        let (s, c) = pair(stays, copy);
        assert!(!time(&s, &c), "refused: {stays} / {copy}");
    }
    for (stays, copy) in [
        ("Fare la demo al prossimo sprint", "Demo al prossimo sprint"),
        ("Il budget è approvato", "Il budget è approvato by Marco"),
        ("Ridurre i costi", "Al fine di ridurre i costi"),
    ] {
        let (s, c) = pair(stays, copy);
        assert!(time(&s, &c), "folds: {stays} / {copy}");
    }
}

#[test]
fn time_words_that_say_something_else_alone_are_no_time() {
    for text in [
        "Il budget è approvato by Marco",
        "Approved by Marco",
        "Il prossimo passo è la demo",
        "Al fine di ridurre i costi",
        "End users see the new page",
        "The last item of the list",
        "Start the migration",
        "We march on with the plan",
        "Inizio lavori al negozio",
    ] {
        assert!(
            said(text, &nobody()).time.is_empty(),
            "{text}: {:?}",
            said(text, &nobody()).time
        );
    }
    for text in [
        "Ship it by Friday",
        "A fine mese",
        "Next week",
        "The end of the month",
        "Launch in March",
        "Launch on 12 March",
        "Venerdì prossimo",
        "Entro l'inizio del trimestre",
    ] {
        assert!(!said(text, &nobody()).time.is_empty(), "{text}");
    }
}

#[test]
fn scope_refuses_a_word_of_scope_of_the_copy_only() {
    let (s, c) = pair(
        "Il pilota si fa a Milano e Roma",
        "Il pilota si fa solo a Milano",
    );
    assert!(!scope(&s, &c));
    let (s, c) = pair("Ogni lunedì il report", "Il report ogni lunedì");
    assert!(scope(&s, &c));
}

#[test]
fn scope_refuses_the_same_words_of_scope_in_another_order() {
    for (stays, copy) in [
        (
            "Assumere più personale e meno consulenti",
            "Assumere meno personale e più consulenti",
        ),
        (
            "Prima il deploy, dopo i test di regressione",
            "Prima i test di regressione, dopo il deploy",
        ),
    ] {
        let (s, c) = pair(stays, copy);
        assert!(!scope(&s, &c), "refused: {stays} / {copy}");
    }
    // In another order, said of other words.
    let (s, c) = pair("Più costi e meno ricavi", "Meno spese e più entrate");
    assert!(!scope(&s, &c));
    let (s, c) = pair(
        "Prima il deploy, dopo i test di regressione",
        "Prima il deploy e dopo i test",
    );
    assert!(scope(&s, &c));
}

/// Two words of scope said of one word on both sides are not swapped ("almeno ogni ora",
/// the stock counts of the run of 6 December 2026, #235); the check runs both ways, so a
/// word of scope said of one word by the item that stays and of another by the copy is
/// refused from either side.
#[test]
fn scope_reads_two_words_said_of_one_word_on_both_sides() {
    let stays = "Le giacenze nella dashboard aggiornate almeno ogni ora";
    let copy = "Le giacenze di magazzino aggiornate almeno ogni ora";
    let (s, c) = pair(stays, copy);
    assert!(scope(&s, &c));
    // A later read's match keeps the reading of #255 (`apply`): not widened.
    assert!(!same_specifics(stays, copy, None));
    for (stays, copy) in [
        // "dopo" of the deploy by the item that stays only.
        (
            "Fare i test prima e dopo il deploy in produzione",
            "Prima il deploy in produzione, dopo i test",
        ),
        // The same, the other way.
        (
            "Prima il deploy in produzione, dopo i test",
            "Fare i test prima e dopo il deploy in produzione",
        ),
    ] {
        let (s, c) = pair(stays, copy);
        assert!(!scope(&s, &c), "refused: {stays} / {copy}");
    }
}

/// The review of #235: a word of scope said again, or in another gender, is not the same
/// words of scope. Reading them as the same folded two facts.
#[test]
fn scope_refuses_a_word_said_again_or_in_another_gender() {
    for (stays, copy) in [
        (
            "Every invoice goes to accounting and every refund to support",
            "Every refund goes to accounting",
        ),
        (
            "Più budget al marketing e più persone alle vendite",
            "Più persone al marketing",
        ),
        (
            "Rimborso automatico per ogni ordine sotto soglia e per ogni reso",
            "Rimborso automatico di ogni abbonamento",
        ),
        (
            "Solo gli admin leggono i log di produzione, e solo in lettura",
            "I log di produzione si leggono solo dalla rete aziendale",
        ),
        // A right copy of the run of 6 December that stays apart for it.
        (
            "Un punto ogni due euro spesi invece di un punto per ogni euro",
            "Un punto ogni due euro spesi",
        ),
        (
            "Le push solo con il consenso dell'utente",
            "Le push solo a chi ha dato il consenso, quindi la campagna arriva solo agli iscritti",
        ),
        (
            "Sconto ai clienti fedeli, con la tariffa massima di spedizione",
            "Sconto massimo ai clienti fedeli sulla spedizione",
        ),
        (
            "Il testo deve avere una dimensione minima di 18",
            "Il testo minimo deve essere a 18",
        ),
    ] {
        let (s, c) = pair(stays, copy);
        assert!(!scope(&s, &c), "refused: {stays} / {copy}");
    }
}

/// The review of #235: a negated clause of the item that stays, even one that shares no
/// word with the copy, tells them apart; setting it aside folded reversals.
#[test]
fn conflict_refuses_a_negated_clause_of_one_side() {
    let facts = |text: &str| Facts::of(&item(text), 0);
    for (stays, copy) in [
        (
            "Rinnovare il contratto con Acme: non se ne parla",
            "Rinnovare il contratto con Acme",
        ),
        (
            "Il rilascio di venerdì? Non si fa.",
            "Il rilascio di venerdì",
        ),
        (
            "Launch the beta to customers: not happening",
            "Launch the beta to customers",
        ),
        (
            "Ship the new checkout; QA has not signed off",
            "Ship the new checkout, testing passed",
        ),
        (
            "Formazione obbligatoria per il personale, non per gli esterni",
            "Formazione obbligatoria per il personale e i freelance",
        ),
        (
            "Il pilota parte a dicembre (budget non stanziato)",
            "Il pilota parte a dicembre, fondi disponibili",
        ),
        (
            "Assumere due sviluppatori (non prima di marzo)",
            "Assumere due sviluppatori subito",
        ),
        (
            "Il pilota parte a dicembre, non a gennaio",
            "Il pilota parte a gennaio",
        ),
        (
            "Rinnoviamo il contratto con Acme? No.",
            "Rinnoviamo il contratto con Acme",
        ),
        (
            "Rinnovare il contratto con Acme: il cliente dice no",
            "Rinnovare il contratto con Acme",
        ),
        // Right copies of the run of 6 December that stay apart for it.
        (
            "Le notifiche push solo a chi ha dato il consenso (opt-in, mai di default)",
            "Le notifiche push solo con consenso dell'utente",
        ),
        (
            "Risolvere il crash al login (timeout della chiamata non gestito)",
            "Sistemare il crash su Android",
        ),
    ] {
        assert!(
            conflict(&facts(stays), &facts(copy)),
            "refused: {stays} / {copy}"
        );
        assert!(
            conflict(&facts(copy), &facts(stays)),
            "refused: {copy} / {stays}"
        );
    }
}

#[test]
fn change_words_refuse_two_changes_or_one_on_one_side() {
    for (stays, copy) in [
        (
            "Approvato il budget della campagna di primavera",
            "Bocciato il budget della campagna di primavera",
        ),
        (
            "Aumentare il budget del marketing per il 2027",
            "Ridurre il budget del marketing per il 2027",
        ),
        (
            "Il contratto con il fornitore viene confermato",
            "Il contratto con il fornitore viene disdetto",
        ),
        (
            "Il prezzo del piano base sale a 20 euro",
            "Il prezzo del piano base scende a 20 euro",
        ),
        (
            "Il lancio è fissato per marzo con il nuovo fornitore",
            "Il lancio viene rimandato",
        ),
        ("We approve the budget", "We reject the budget"),
        ("Add the export button", "Drop the export button"),
        (
            "La proposta del fornitore è stata accettata",
            "La proposta del fornitore è stata respinta",
        ),
        ("Il contratto viene prorogato", "Il contratto viene chiuso"),
        (
            "Il vecchio fornitore viene sostituito",
            "Il vecchio fornitore viene eliminato",
        ),
    ] {
        let (s, c) = pair(stays, copy);
        assert!(!change_words(&s, &c), "refused: {stays} / {copy}");
    }
    // The same change in other words, and words that confirm, include or add what the
    // item says.
    for (stays, copy) in [
        (
            "Il lancio viene rimandato ad aprile",
            "Lancio rimandato ad aprile",
        ),
        (
            "Il rilascio slitta ad aprile",
            "Il rilascio è spostato ad aprile",
        ),
        ("La demo è rinviata", "La demo è rimandata"),
        (
            "Le notifiche push del panettone",
            "Restano confermate le notifiche push del panettone",
        ),
        (
            "Aggiornare il documento con il buddy",
            "Aggiornare il documento, includendo il buddy",
        ),
        (
            "Il modulo badge nel percorso",
            "Aggiungere il modulo badge al percorso",
        ),
    ] {
        let (s, c) = pair(stays, copy);
        assert!(change_words(&s, &c), "folds: {stays} / {copy}");
    }
}

#[test]
fn change_words_are_whole_where_a_start_would_match_other_words() {
    let changes = |text: &str| said(text, &nobody()).change;
    for text in [
        "Salvare il file nella cartella condivisa",
        "Il salone resta prenotato",
        "La taglia della felpa è la M",
        "Ordine di approvvigionamento della carta",
        "Address the issue",
        "Comprare la cancelleria",
        "Riparare il cancello",
        "I test di accettazione",
        "Confermare la sala",
        "Includere il buddy",
    ] {
        assert!(changes(text).is_empty(), "{text}: {:?}", changes(text));
    }
    for (text, change) in [
        ("Il prezzo sale", Change::Increase),
        ("Taglio del budget", Change::Decrease),
        ("Cancellare la riunione", Change::Cancel),
        ("Cancel the meeting", Change::Cancel),
        ("Rinviato a lunedì", Change::Postpone),
        ("Slitta a lunedì", Change::Postpone),
        ("La richiesta è accettata", Change::Approve),
        ("La richiesta è respinta", Change::Reject),
        ("Eliminare il vecchio export", Change::Remove),
        ("Prorogare il contratto", Change::Extend),
    ] {
        assert!(changes(text).contains(&change), "{text}");
    }
}

#[test]
fn names_refuse_a_name_of_the_copy_only_and_two_lists() {
    for (stays, copy) in [
        ("Il pilota si fa a Milano", "Il pilota si fa a Roma"),
        (
            "Il pilota parte con Acme, Beta e Gamma",
            "Il pilota parte con Acme e Beta",
        ),
    ] {
        let (s, c) = pair(stays, copy);
        assert!(!names(&s, &c), "refused: {stays} / {copy}");
    }
    let (s, c) = pair("Il pilota si fa a Milano e Roma", "Pilota a Milano");
    assert!(names(&s, &c));
}

#[test]
fn a_capitalised_first_word_is_a_name_when_the_source_writes_it_so_elsewhere() {
    let stays = "Il servizio ordini userà Postgres come database principale";
    let copy = "Mongo come database del servizio ordini";
    // Written with a capital in another item of the source, or the name of a project.
    for names_of in [
        NameWords::of(
            Vec::<String>::new(),
            [stays, copy, "Valutare Mongo per i log"],
            Vec::<String>::new(),
        ),
        NameWords::of(Vec::<String>::new(), [stays, copy], ["Mongo"]),
        NameWords::of(["Mongo"], [stays, copy], Vec::<String>::new()),
    ] {
        assert!(!names(&said(stays, &names_of), &said(copy, &names_of)));
    }
    // Known limit: a first word the source never writes otherwise is read as a word.
    let (s, c) = pair(stays, copy);
    assert!(names(&s, &c));
}

#[test]
fn says_more_refuses_a_deadline_project_or_owner_only_the_copy_has() {
    let stays = || item("Mario invia il preventivo al cliente");
    let with = |f: fn(&mut ProposedItem)| {
        let mut copy = item("Preventivo al cliente da Mario");
        f(&mut copy);
        copy
    };
    let deadline = with(|c| c.due_on = Some("2026-12-11".into()));
    let project = with(|c| c.project = Some("p1".into()));
    let owner = with(|c| c.owner = Some(Owner::Named("Mario".into())));
    let reason = with(|c| c.reason = Some("Lo chiede il cliente".into()));
    for pinned in [false, true] {
        assert!(says_more(&stays(), &deadline, pinned));
        assert!(says_more(&stays(), &project, pinned));
        assert!(says_more(&stays(), &owner, pinned));
    }
    // What only the item that stays has is kept: no loss.
    let mut with_project = stays();
    with_project.project = Some("p1".into());
    with_project.due_on = Some("2026-12-11".into());
    assert!(!says_more(
        &with_project,
        &item("Preventivo al cliente"),
        false
    ));
    // A reason is taken into a new item, never into an earlier one.
    assert!(!says_more(&stays(), &reason, false));
    assert!(says_more(&stays(), &reason, true));
    // What the item that stays has too is no more.
    let mut full = stays();
    full.due_on = Some("2026-12-18".into());
    full.project = Some("p1".into());
    full.owner = Some(Owner::Named("Mario Rossi".into()));
    let mut copy = item("Preventivo al cliente");
    copy.project = Some("p1".into());
    assert!(!says_more(&full, &copy, true));
}

#[test]
fn chain_refuses_what_either_side_stood_for() {
    let facts = |item: &ProposedItem| Facts::of(item, 0);
    let mut alpha = item("Aggiornare la documentazione");
    alpha.project = Some("alpha".into());
    let stays = item("Aggiornare la documentazione");
    let mut beta = item("Aggiornare la doc API per Beta");
    beta.project = Some("beta".into());
    let copy = item("Aggiornare la doc");
    // The item that stays stood for Alpha's; the copy for Beta's.
    let stays_side = [(&stays, facts(&stays)), (&alpha, facts(&alpha))];
    let copy_side = [(&copy, facts(&copy)), (&beta, facts(&beta))];
    assert!(chain(&stays_side, &copy_side));
    assert!(!chain(&stays_side[..1], &copy_side[..1]));
    // A reversal folded earlier into the copy is a conflict too.
    let not = item("Non aggiornare la documentazione");
    assert!(chain(
        &stays_side[..1],
        &[(&copy, facts(&copy)), (&not, facts(&not))]
    ));
}

#[test]
fn kinds_and_conflict_follow_the_fold() {
    assert!(kinds(ItemKind::Action, ItemKind::Requirement));
    assert!(!kinds(ItemKind::Action, ItemKind::Decision));
    assert!(!kinds(ItemKind::Requirement, ItemKind::OpenQuestion));
    let yes = item("Usiamo Postgres per il portale");
    let no = item("Non usiamo Postgres per il portale");
    assert!(conflict(&Facts::of(&yes, 0), &Facts::of(&no, 1)));
    assert!(!conflict(&Facts::of(&yes, 0), &Facts::of(&yes, 1)));
}

#[test]
fn every_guard_has_a_name() {
    let names: BTreeSet<&str> = Guard::ALL.iter().map(|g| g.as_str()).collect();
    assert_eq!(names.len(), Guard::ALL.len());
}
