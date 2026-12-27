//! The dictionaries that ship with the app, on real text: English's word list, Brazilian
//! Portuguese (VERO) and Spanish (RLA-ES), read from `assets/dictionaries` as the app reads them
//! once extracted. The other tests use tiny dictionaries of a few words, which say nothing of
//! what somebody writing a letter sees underlined.

use std::path::Path;
use std::sync::Once;

use localwriter_proof::{IssueKind, ProofLang, check_spelling_in, is_correct_in, suggest_in};

/// Read the bundled files from now on. The whole test program shares one search folder.
fn bundled() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        localwriter_proof::set_dictionaries_folder(Some(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/dictionaries")));
    });
}

/// The misspellings of a text, each once.
fn marked(text: &str, lang: ProofLang) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for i in check_spelling_in(text, lang).into_iter().filter(|i| i.kind == IssueKind::Spelling) {
        let w = text[i.start..i.end].to_string();
        if !out.contains(&w) {
            out.push(w);
        }
    }
    out
}

fn wrongly_marked<'a>(words: &[&'a str], lang: ProofLang) -> Vec<&'a str> {
    words.iter().copied().filter(|w| !marked(w, lang).is_empty()).collect()
}

/// Every misspelling is marked and its correction is among the first `within` suggestions.
fn corrected(pairs: &[(&str, &str)], lang: ProofLang, within: usize) -> Vec<String> {
    let mut bad = Vec::new();
    for (wrong, right) in pairs {
        if is_correct_in(wrong, lang) {
            bad.push(format!("{wrong}: not marked"));
            continue;
        }
        let s = suggest_in(wrong, 6, lang);
        if !s.iter().take(within).any(|x| x == right) {
            bad.push(format!("{wrong}: {s:?}, not {right}"));
        }
    }
    bad
}

const PT: &str = include_str!("texts/pt_BR.txt");
const ES: &str = include_str!("texts/es_ES.txt");
const EN: &str = include_str!("texts/en.txt");

#[test]
fn portuguese_words() {
    bundled();
    let bad = wrongly_marked(
        &[
            // Accents, and the 1990 agreement (no umlaut, no accent on open diphthongs, new hyphens).
            "coração",
            "você",
            "às",
            "à",
            "é",
            "pôde",
            "pôr",
            "têm",
            "vêm",
            "ideia",
            "plateia",
            "heroico",
            "voo",
            "leem",
            "creem",
            "frequente",
            "linguiça",
            "tranquilo",
            "autoescola",
            "antissocial",
            "contrarregra",
            "micro-ondas",
            "anti-inflamatório",
            "autoestima",
            "para-choque",
            "guarda-chuva",
            "segunda-feira",
            "bem-vindo",
            "mal-educado",
            "recém-nascido",
            "ex-presidente",
            "pré-escola",
            "pós-graduação",
            // Pronouns after and inside the verb.
            "fazê-lo",
            "dizê-la",
            "comprá-los",
            "vendê-las",
            "disse-lhe",
            "sentou-se",
            "levá-lo",
            "pô-lo",
            "fi-lo",
            "deu-me",
            "encontrá-la-ei",
            "dir-se-ia",
            "far-se-á",
            "dar-lhe-ia",
            "contar-me-ão",
            // Plurals and conjugation.
            "corações",
            "pães",
            "cidadãos",
            "anéis",
            "fáceis",
            "lápis",
            "quaisquer",
            "escreveríamos",
            "fizéssemos",
            "tivéramos",
            "estivesse",
            "houvesse",
            "vieram",
            "vêm",
            "propuseram",
            "soubéssemos",
            "cantaríeis",
            // Names, acronyms, numbers with units, addresses.
            "Brasil",
            "São Paulo",
            "João",
            "Maria",
            "Fortaleza",
            "IBGE",
            "USP",
            "10km",
            "25kg",
            "3º",
            "1ª",
            "https://www.exemplo.com.br/pagina",
            "maria@exemplo.com.br",
            // Apostrophes, straight and typographic.
            "copo d'água",
            "copo d’água",
            "pau-d'arco",
            "estrela-d’alva",
            // Capitals, at the start of a sentence and whole.
            "Coração",
            "CORAÇÃO",
            "ATENÇÃO",
            "INFORMAÇÕES",
            "Guarda-Chuva",
        ],
        ProofLang::Pt,
    );
    assert_eq!(bad, [""; 0]);
    let bad = corrected(
        &[
            ("coraçao", "coração"),
            ("voce", "você"),
            ("nao", "não"),
            ("saude", "saúde"),
            ("exceçao", "exceção"),
            ("excessão", "exceção"),
            ("concerteza", "com certeza"),
            ("impramir", "imprimir"),
            ("previlégio", "privilégio"),
            ("mendingo", "mendigo"),
            ("pesquiza", "pesquisa"),
            ("analizar", "analisar"),
            ("quizer", "quiser"),
            ("atravéz", "através"),
            ("beneficiente", "beneficente"),
            ("frustado", "frustrado"),
            ("idéia", "ideia"),
            ("freqüente", "frequente"),
            ("documeto", "documento"),
            ("escrver", "escrever"),
        ],
        ProofLang::Pt,
        3,
    );
    assert_eq!(bad, [""; 0]);
}

#[test]
fn spanish_words() {
    bundled();
    let bad = wrongly_marked(
        &[
            "corazón",
            "también",
            "así",
            "él",
            "sí",
            "aún",
            "guion",
            "solo",
            "sólo",
            "pingüino",
            "vergüenza",
            "año",
            "niño",
            "canción",
            "canciones",
            "teórico-práctico",
            "franco-alemán",
            "ex presidente",
            "socioeconómico",
            "decírselo",
            "dámelo",
            "contándoles",
            "levantándose",
            "sentémonos",
            "vámonos",
            "hacerlo",
            "comprárselas",
            "díselo",
            "luces",
            "lápices",
            "jóvenes",
            "exámenes",
            "cualesquiera",
            "escribiríamos",
            "hubiésemos",
            "tuviéramos",
            "condujeron",
            "quepo",
            "yendo",
            "España",
            "Madrid",
            "José",
            "María",
            "Bogotá",
            "ONU",
            "RENFE",
            "10km",
            "25kg",
            "3.º",
            "1.ª",
            "https://www.ejemplo.es/pagina",
            "maria@ejemplo.es",
            "Corazón",
            "CORAZÓN",
            "ATENCIÓN",
            "INFORMACIÓN",
            "¿Quién?",
            "¡Qué!",
            "vosotros",
            "habláis",
            "comisteis",
        ],
        ProofLang::Es,
    );
    // The dictionary lacks it.
    assert_eq!(bad, ["vámonos"]);
    let bad = corrected(
        &[
            ("corazon", "corazón"),
            ("tambien", "también"),
            ("cancion", "canción"),
            ("exámen", "examen"),
            ("dijistes", "dijiste"),
            ("desición", "decisión"),
            ("nesecario", "necesario"),
            ("escribrir", "escribir"),
            ("documeto", "documento"),
            ("verguenza", "vergüenza"),
            ("pinguino", "pingüino"),
            ("aprobechar", "aprovechar"),
            ("hechar", "echar"),
            ("absorver", "absorber"),
            ("travajo", "trabajo"),
        ],
        ProofLang::Es,
        3,
    );
    assert_eq!(bad, [""; 0]);
}

#[test]
fn english_words() {
    let bad = wrongly_marked(
        &[
            "don't",
            "don’t",
            "it's",
            "it’s",
            "we'll",
            "they’ve",
            "o'clock",
            "o’clock",
            "children",
            "children's",
            "mice",
            "wolves",
            "running",
            "stopped",
            "happiest",
            "well-known",
            "mother-in-law",
            "twenty-one",
            "co-operate",
            "naïve",
            "café",
            "résumé",
            "London",
            "Microsoft",
            "Google",
            "NASA",
            "PhD",
            "10km",
            "25kg",
            "3rd",
            "https://www.example.com/page",
            "mary@example.com",
            "ATTENTION",
            "INFORMATION",
            "email",
            "website",
            "online",
            "smartphone",
            "database",
            "wouldn’t’ve",
            "rock ’n’ roll",
            "color",
            "center",
            "organize",
            "traveled",
        ],
        ProofLang::En,
    );
    assert_eq!(bad, ["wouldn’t’ve"]);
    let bad = corrected(
        &[
            ("recieve", "receive"),
            ("seperate", "separate"),
            ("definately", "definitely"),
            ("occured", "occurred"),
            ("tommorow", "tomorrow"),
            ("accomodate", "accommodate"),
            ("neccessary", "necessary"),
            ("goverment", "government"),
            ("begining", "beginning"),
            ("beleive", "believe"),
            ("documnet", "document"),
            ("writting", "writing"),
        ],
        ProofLang::En,
        3,
    );
    assert_eq!(bad, [""; 0]);
    for (lang, right, wrong) in [
        (ProofLang::EnGb, ["colour", "centre", "travelled", "tyre", "cheque", "organise"], ["color", "center"]),
        (ProofLang::EnCa, ["colour", "centre", "travelled", "cheque", "organize", "tire"], ["color", "tyre"]),
    ] {
        assert_eq!(wrongly_marked(&right, lang), [""; 0], "{lang:?}");
        assert_eq!(wrongly_marked(&wrong, lang), wrong, "{lang:?}");
    }
}

/// A form with the consonant doubled wrongly, or not doubled, isn't what the rules made of it.
#[test]
fn english_doubled_consonants() {
    let wrong =
        ["begining", "occured", "writting", "refered", "stoped", "planed out", "commited", "runing", "hopeing", "droped", "prefered", "geting"];
    let missed: Vec<_> = wrong.iter().filter(|w| marked(w, ProofLang::En).is_empty()).collect();
    // Words too: of the plane, and of the stope of a mine.
    assert_eq!(missed, [&"stoped", &"planed out"]);
    let right = [
        "beginning",
        "occurred",
        "writing",
        "referred",
        "stopped",
        "committed",
        "running",
        "hoping",
        "hopping",
        "blogging",
        "chagrined",
        "ricocheted",
        "raged",
        "pining",
        "scared",
        "stared",
        "taping",
        "opened",
        "visited",
        "focused",
        "mapped",
        "formatted",
        "benefited",
        "benefitted",
        "worshiped",
        "fined",
        "tiler",
        "leveraged",
        "emailed",
        "uploading",
        "taller",
        "bigger",
        "boxed",
        "fixing",
        "showed",
        "played",
        "canceled",
        "modeling",
    ];
    assert_eq!(wrongly_marked(&right, ProofLang::En), [""; 0]);
}

/// The same misspellings behind a prefix, where the rules start from the prefixed word (`reset`).
#[test]
fn english_misspellings_with_a_prefix() {
    let wrong = "reseting reoccured reopenned resubmited overwriteing misjudgeing unwraped unpluged unziped uncoverred discoverred \
        rewriteing overtakeing forgiveing exchangeing outputing typeseting handwritting overruning sidesteped involveing upgradeing";
    let wrong: Vec<&str> = wrong.split_whitespace().collect();
    assert_eq!(wrongly_marked(&wrong, ProofLang::En), wrong);
    let right = "resetting reoccurred reopened resubmitted overwriting misjudging unwrapped unplugged unzipped uncovered discovered \
        rewriting overtaking forgiving exchanging outputting typesetting handwriting overrunning sidestepped involving upgrading \
        reediting reentering remarketing undercover";
    let right: Vec<&str> = right.split_whitespace().collect();
    assert_eq!(wrongly_marked(&right, ProofLang::En), [""; 0]);
}

/// Right words whose undoubled, or doubled, twin the list has too: a rule that takes one of a pair
/// for the misspelling of the other marks these. Marking a right word is the worse mistake.
#[test]
fn english_right_words_with_a_twin() {
    let right = "planner stripped stripping mopped mopper jarred jarring gagged gagging lobbed scarred scarring ridding snipping \
        snipped shamming shammed gridded unplanned rimmer snipper sparrer lammed reffed funner funnest bused busing gossiper gossiped \
        rappeled rappeling rappelled tinseled tinselled lapeled lapelled kidnaped kidnapped hopped hoping hopping robbed canned pinned \
        starred starring barring tapped matted ratted planed planned dined dinning bidding winning whined spinning biased focused \
        focussed targeted budgeted worshiper worshipper traveler traveller canceled cancelled programed programmed benefited benefitted \
        combated bussed bussing hiccuped hiccupped ricocheted ricochetted chagrined abetted abhorred admitting deferred writer wrapping \
        gapped rapped capped taping tapping caning canning staring striped stripped sloping slopping baring moping mopping toping topping";
    let right: Vec<&str> = right.split_whitespace().collect();
    assert_eq!(wrongly_marked(&right, ProofLang::En), [""; 0]);
}

fn decomposed(s: &str) -> String {
    const PAIRS: [(char, &str); 14] = [
        ('á', "a\u{301}"),
        ('é', "e\u{301}"),
        ('í', "i\u{301}"),
        ('ó', "o\u{301}"),
        ('ú', "u\u{301}"),
        ('ã', "a\u{303}"),
        ('õ', "o\u{303}"),
        ('ñ', "n\u{303}"),
        ('â', "a\u{302}"),
        ('ê', "e\u{302}"),
        ('ô', "o\u{302}"),
        ('à', "a\u{300}"),
        ('ç', "c\u{327}"),
        ('ü', "u\u{308}"),
    ];
    let mut out = String::new();
    for c in s.chars() {
        match PAIRS.iter().find(|(p, _)| *p == c) {
            Some((_, d)) => out.push_str(d),
            None => out.push(c),
        }
    }
    out
}

/// The words of `text` marked, which must be exactly `limits`: right words the dictionary lacks.
/// Decomposed, with typographic apostrophes and in capitals, nothing more is marked.
fn reads(text: &str, lang: ProofLang, limits: &[&str]) {
    assert!(localwriter_proof::words(text).len() > 1800);
    assert_eq!(marked(text, lang), limits);
    assert_eq!(marked(&decomposed(text), lang), limits, "decomposed");
    assert_eq!(marked(&text.replace('\'', "\u{2019}"), lang), limits, "typographic apostrophes");
    assert_eq!(marked(&text.to_uppercase(), lang), [""; 0], "capitals");
}

/// About two thousand words of plain prose a language, written for this test.
#[test]
fn prose() {
    bundled();
    reads(PT, ProofLang::Pt, &[]);
    reads(ES, ProofLang::Es, &["derribarla", "desmoldarlo", "librito"]);
    reads(EN, ProofLang::En, &["banknotes", "shoebox"]);
}

/// European Portuguese is checked with the Brazilian dictionary (it lacks `receção`).
#[test]
fn regional_tags_use_the_bundled_dictionaries() {
    bundled();
    for tag in ["es", "es-ES", "pt", "pt-PT"] {
        let lang = ProofLang::from_tag(Some(tag));
        let (right, wrong) = if tag.starts_with("es") { ("corazón", "corazon") } else { ("coração", "coraçao") };
        assert!(lang.is_proofed(), "{tag}");
        assert!(is_correct_in(right, lang) && !is_correct_in(wrong, lang), "{tag}");
    }
}
