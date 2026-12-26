//! Input history persistence, plus redaction and retention boundaries.
use kumi::history::*;
#[test]
fn history_persists_between_conversations_without_secrets() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("input-history");
    let mut history = open_input_history(Some(file.clone()), vec!["private-token".into()]);
    history.add("make the bass wider");
    history.add("make the bass wider");
    history.add("/new");
    history.add("  /memory project singer | private direction");
    history.add("/memory\tedit bad-id | private direction");
    history.keep("/memory find singer");
    assert_eq!(history.entries(), ["make the bass wider", "/new"]);
    history.add("use my key private-token and sk-abcdefghijklmnopqrstuvwxyz012345");
    assert_eq!(
        open_input_history(Some(file.clone()), vec![]).entries(),
        ["make the bass wider", "/new", "use my key [redacted] and [redacted]"]
    );
    let saved = std::fs::read_to_string(&file).unwrap();
    assert!(!saved.contains("private-token"));
    assert!(!saved.contains("sk-"));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(file).unwrap().permissions().mode() & 0o777, 0o600);
    }
}
#[test]
fn key_formats_and_labels_are_redacted_and_terminal_controls_removed() {
    for key in [
        "sk-1234567890abcdefgh",
        "pk-1234567890abcdefgh",
        "rk-1234567890abcdefgh",
        "AIza1234567890abcdefghij12345",
        "ghp_1234567890abcdefghij12345",
        "xoxb-1234567890abcdefgh",
        "eyJabcdefgh123.abcdefgh12345.abcdefgh12345",
        "abcdefghijklmnop1234567890abcdefgh",
    ] {
        assert_eq!(history_text(&format!("use {key}"), &[]), "use [redacted]", "{key}");
    }
    assert_eq!(
        history_text("api_key = abc token: xyz password=q secret: hidden", &[]),
        "api_key = [redacted] token: [redacted] password=[redacted] secret: [redacted]"
    );
    assert_eq!(history_text("\x1b[31mred\x1b[0m", &[]), "red");
    // The file keeps a long one cut, ending so: brought back later, it isn't sent again unawares as if whole.
    assert_eq!(history_text(&"x".repeat(5000), &[]), format!("{}…", "x".repeat(4095)));
}
#[test]
fn history_recovers_valid_lines_compacts_and_survives_unwritable_storage() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("history");
    std::fs::write(&file, "\"first\"\n{broken\n42\n\"token: secret\"\n").unwrap();
    let mut history = open_input_history(Some(file.clone()), vec![]);
    assert_eq!(history.entries(), ["first", "token: [redacted]"]);
    for i in 0..999 {
        history.add(&format!("request {i}"));
    }
    assert_eq!(history.entries().len(), 500);
    assert_eq!(std::fs::read_to_string(&file).unwrap().lines().count(), 500);
    assert_eq!(history.entries()[0], "request 499");
    let mut broken = open_input_history(Some(file.join("not-a-directory")), vec![]);
    broken.add("still usable");
    assert_eq!(broken.entries(), ["still usable"]);
}
#[test]
fn a_draft_cleared_with_ctrl_c_is_kept_whole_while_kumi_runs_and_never_written() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("input-history");
    let mut history = open_input_history(Some(file.clone()), vec!["private-token".into()]);
    history.add("sent once");
    // Longer than a sent message is kept, and redacted as one is.
    let draft = format!("{} with private-token", "a long draft ".repeat(400));
    history.keep(&draft);
    assert_eq!(history.entries().len(), 2);
    assert_eq!(history.entries()[1], draft.replace("private-token", "[redacted]"));
    history.add("sent twice");
    assert_eq!(open_input_history(Some(file.clone()), vec![]).entries(), ["sent once", "sent twice"]);
    // When the file is written again whole, it still has only what was sent.
    for i in 0..998 {
        history.add(&format!("message {i}"));
    }
    history.keep("cleared just before the file is compacted");
    history.add("the last one");
    let saved = std::fs::read_to_string(&file).unwrap();
    assert!(!saved.contains("cleared just before") && !saved.contains("a long draft"));
    assert_eq!(saved.lines().count(), 499);
    assert_eq!(history.entries().len(), 500);
    assert_eq!(history.entries()[498], "cleared just before the file is compacted");
    // A draft cleared, then brought back with ↑ and sent, is written then, and stays one entry.
    history.keep("cleared, then sent");
    history.add("cleared, then sent");
    assert_eq!(history.entries().iter().filter(|entry| *entry == "cleared, then sent").count(), 1);
    assert_eq!(open_input_history(Some(file.clone()), vec![]).entries().last().map(String::as_str), Some("cleared, then sent"));
}
#[test]
fn a_conversations_log_takes_keys_out_of_its_words_as_the_history_does() {
    let redact = log_redactor(vec!["private-token-1234".into(), "private-token".into(), "none".into(), String::new()]);
    for key in [
        "sk-1234567890abcdefgh",
        "AIza1234567890abcdefghij12345",
        "ghp_1234567890abcdefghij12345",
        "xoxb-1234567890abcdefgh",
        "eyJabcdefgh123.abcdefgh12345.abcdefgh12345",
        "abcdefghijklmnop1234567890abcdefgh",
    ] {
        assert_eq!(redact(&format!("use {key}")), "use [redacted]", "{key}");
        assert_eq!(history_text(&format!("use {key}"), &[]), redact(&format!("use {key}")), "{key}");
    }
    assert_eq!(redact("api_key = abc token: xyz"), "api_key = [redacted] token: [redacted]");
    // The keys this computer knows, a longer one before one it holds.
    assert_eq!(redact("my private-token-1234 and private-token"), "my [redacted] and [redacted]");
    // The words are otherwise as they were: lines, spacing, length and what the screen cleans as it draws them. A "key"
    // too short to be one is a word.
    let long = format!("  one\n\ttwo \x1b[31mred\x1b[0m {}\n", "x".repeat(5000));
    assert_eq!(redact(&long), long);
    assert_eq!(redact("none of the tracks"), "none of the tracks");
}
#[test]
fn a_conversations_log_keeps_the_names_its_about_and_still_takes_keys_out() {
    let redact = log_redactor(vec![]);
    // A sample's, a preset's, a bounce's and a file's name: joined with `_` or `-`, they're what the conversation is about.
    for words in [
        "Load KSHMR_Acoustic_Guitar_Loop_04_Am_100bpm on track 2",
        "Try the preset Analog_Pad_Warm_Dark_Evolving_02 from Vital",
        "the bounce is in Night-Drive-Final-Master-2026-10-28-v3",
        "from ~/Samples/OS_UNM_100_drum_loop_crash_kit_Am_wet.wav",
    ] {
        assert_eq!(redact(words), words);
    }
    // A key without a known shape is still taken out: letters and digits alone, as a Mistral key, or a Groq key's after
    // its prefix.
    assert_eq!(redact("use Zx9qL2mN8pR4tV6wY1aB3cD5eF7gH0jK here"), "use [redacted] here");
    assert_eq!(redact("gsk_0aB1cD2eF3gH4iJ5kL6mN7oP8qR9sT0uV1wX2yZ3aB4cD5eF6gH"), "gsk_[redacted]");
    // The input history takes out what it always did, the joined forms too.
    assert_eq!(history_text("Load KSHMR_Acoustic_Guitar_Loop_04_Am_100bpm on track 2", &[]), "Load [redacted] on track 2");
}
#[test]
fn a_long_run_is_read_once_through() {
    // Half a million starts a pattern that looked ahead from each would scan to the end from.
    let long = "a-".repeat(150_000);
    let began = std::time::Instant::now();
    assert_eq!(history_text(&long, &[]).chars().count(), 4096);
    assert_eq!(log_redactor(vec![])(&long), long);
    let run = format!("{}1", "a".repeat(300_000));
    assert_eq!(log_redactor(vec![])(&run), "[redacted]");
    assert!(began.elapsed() < std::time::Duration::from_secs(5), "{:?}", began.elapsed());
}

// #645: a message sent stays whole among the entries while Kumi runs, so ↑ brings all of it back; the file keeps it cut
// to 4,096 characters, ending so.
#[test]
fn a_message_sent_stays_whole_while_kumi_runs_and_the_file_keeps_it_cut() {
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("input-history");
    let long = "x".repeat(10_000);
    let mut history = open_input_history(Some(file.clone()), vec![]);
    history.add(&long);
    history.add("then this");
    assert_eq!(history.entries(), [long.clone(), "then this".to_string()]);
    let again = open_input_history(Some(file), vec![]);
    assert_eq!(again.entries(), [format!("{}…", "x".repeat(4095)), "then this".to_string()]);
}
