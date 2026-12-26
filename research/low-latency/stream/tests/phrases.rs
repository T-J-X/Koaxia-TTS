use koaxia_stream::{Error, Lexicon, MAX_TEXT_BYTES, Phrases, for_own_voice};

fn fragments(text: &str, width: usize) -> Vec<String> {
    let mut phrases = Phrases::default();
    let mut out = Vec::new();
    for chunk in text.as_bytes().chunks(width) {
        out.extend(phrases.push_bytes(chunk).unwrap());
    }
    out.extend(phrases.finish().unwrap());
    out
}

#[test]
fn six_lines_keep_the_workers_sentences_at_every_packet_width() {
    let words = Lexicon::default();
    let lines = include_str!("../../../../app/sovits/tests/data/lines.txt");
    assert_eq!(lines.lines().count(), 6);
    for text in lines.lines() {
        let clean = Phrases::prepare(text, None, &words);
        let expected = for_own_voice(&clean, &words);
        for width in 1..=clean.len() {
            assert_eq!(fragments(&clean, width), expected, "width {width}");
        }
    }
}

#[test]
fn hold_the_shared_rules_except_the_deliberate_change_for_dotted_initials() {
    let vectors: serde_json::Value =
        serde_json::from_str(include_str!("../../../../server/tests/voice_vectors.json")).unwrap();
    let words = Lexicon::parse(vectors["words"].as_str().unwrap());
    for row in vectors["sentences"].as_array().unwrap() {
        let text = row[0].as_str().unwrap();
        let expected: Vec<String> = serde_json::from_value(row[1].clone()).unwrap();
        assert_eq!(for_own_voice(text, &words), expected);
        let clean = words.apply(text);
        for width in [1, 3, 13, MAX_TEXT_BYTES] {
            if text == "A.B.C. and U.S. too" {
                assert_eq!(fragments(&clean, width), ["A B C and U S too"]);
            } else {
                assert_eq!(fragments(&clean, width), expected, "{text:?}, width {width}");
            }
        }
    }
}

#[test]
fn markup_and_multiword_lexicons_resolve_once_before_fragmentation() {
    let shared = Lexicon::parse("ready check = roll call");
    let words = Lexicon::parse("roll call = call the roll");
    let clean = Phrases::prepare("{sp:3} ready   check! Kill {rt8} now.", Some(&shared), &words);
    assert_eq!(fragments(&clean, 1), ["call the roll.", "Kill skull now."]);
    let clean = Phrases::prepare("|Hitem:45|h[Shard of dusk]|h. https://example.com/path", None, &words);
    assert_eq!(fragments(&clean, 2), ["Shard of dusk.", "a link"]);
}

#[test]
fn no_premature_cut_at_a_decimal_title_or_initial() {
    let mut phrases = Phrases::default();
    for part in ["Meet Dr.", " A. ", "Dragon at 3:", "30 for 2.", "75 gold.", " "] {
        assert!(phrases.push(part).unwrap().is_empty());
    }
    assert_eq!(
        phrases.push("Go").unwrap(),
        ["Meet doctor A Dragon at 3:30 for 2.75 gold."]
    );
    assert_eq!(phrases.finish().unwrap(), ["Go"]);
    assert_eq!(
        fragments("Try U.S. servers, e.g. the usual one.", 1),
        ["Try U S servers, for example the usual one."]
    );
}

#[test]
fn only_opt_in_clauses_cut_at_commas_and_never_inside_numbers() {
    let mut phrases = Phrases::with_clauses(16);
    assert!(phrases.push("Quick, pay 1,").unwrap().is_empty());
    assert!(phrases.push("000 gold; ").unwrap().is_empty());
    assert_eq!(phrases.push("then wave, friend!").unwrap(), ["Quick, pay 1,000 gold,"]);
    assert_eq!(phrases.finish().unwrap(), ["then wave, friend."]);
    assert_eq!(
        fragments("Quick, pay 1,000 gold; then wave, friend!", 1),
        ["Quick, pay 1,000 gold, then wave, friend."]
    );
}

#[test]
fn utf8_is_strict_including_when_truncated_after_a_valid_prefix() {
    let text = "“Café” — the inn. 🐉 Été.";
    assert_eq!(fragments(text, 1), fragments(text, text.len()));
    let mut bad = Phrases::default();
    assert!(bad.push_bytes(b"Go. \xe2").unwrap().is_empty());
    assert_eq!(bad.push_bytes(&[0xFF]), Err(Error::InvalidUtf8));
    assert_eq!(bad.push("More"), Err(Error::InvalidUtf8));
    assert_eq!(bad.finish(), Err(Error::InvalidUtf8));
    let mut short = Phrases::default();
    assert!(short.push_bytes(b"Go. \xe2\x88").unwrap().is_empty());
    assert_eq!(short.finish(), Err(Error::InvalidUtf8));
}

#[test]
fn total_input_is_bounded_even_when_phrases_were_released() {
    let mut phrases = Phrases::default();
    assert_eq!(phrases.push("Go. N").unwrap(), ["Go."]);
    let fill = " ".repeat(MAX_TEXT_BYTES - 5);
    assert!(phrases.push(&fill).unwrap().is_empty());
    assert_eq!(phrases.push("!"), Err(Error::TooLong));
    assert_eq!(phrases.finish(), Err(Error::TooLong));
}

#[test]
fn terminal_initials_keep_one_sentence_stop() {
    assert_eq!(
        fragments("Queue on U.S. servers at 4 p.m.", 1),
        ["Queue on U S servers at 4 P M."]
    );
    assert_eq!(fragments("Try A.B.C. ", 2), ["Try A B C."]);
    assert_eq!(fragments("Try the U.S.", 1), ["Try the U S."]);
}

#[test]
fn the_first_phrase_can_play_while_a_second_one_is_still_arriving() {
    use koaxia_stream::{Event, Worker};
    use std::sync::mpsc;
    use std::time::Duration;

    const WAIT: Duration = Duration::from_secs(5);
    // A bounded input here stands in for a source of already cleaned text.
    // One rendering call owns all fragments, irrespective of packet count.
    let (send, fragments) = mpsc::sync_channel::<Option<Vec<u8>>>(5);
    let worker = Worker::spawn(move |_, out| {
        let mut phrases = Phrases::with_clauses(8);
        let mut rendered = Vec::new();
        let mut render = |phrase: String| -> Result<(), String> {
            let frame = vec![phrase.len() as i16];
            rendered.push(phrase);
            out.send(frame).map_err(|e| e.to_string())
        };
        while let Some(part) = fragments.recv_timeout(WAIT).map_err(|e| e.to_string())? {
            for phrase in phrases.push_bytes(&part).map_err(|e| e.to_string())? {
                render(phrase)?;
            }
        }
        for phrase in phrases.finish().map_err(|e| e.to_string())? {
            render(phrase)?;
        }
        Ok(rendered)
    })
    .unwrap();
    let line = worker.submit(String::new()).unwrap();
    send.send(Some(b"Go to the caf\xc3".to_vec())).unwrap();
    send.send(Some(b"\xa9, a".to_vec())).unwrap();
    let expected = ["Go to the café,", "and get 2.5 gold."].map(str::to_string);
    assert_eq!(line.recv_timeout(WAIT), Ok(Event::Pcm(vec![expected[0].len() as i16])));
    send.send(Some(b"nd get 2.".to_vec())).unwrap();
    send.send(Some(b"5 gold!".to_vec())).unwrap();
    send.send(None).unwrap();
    assert_eq!(line.recv_timeout(WAIT), Ok(Event::Pcm(vec![expected[1].len() as i16])));
    assert_eq!(line.recv_timeout(WAIT), Ok(Event::Done(Ok(expected.to_vec()))));
    worker.shutdown(WAIT).unwrap();
}

#[test]
fn first_committed_byte_on_each_of_the_six_lines() {
    fn first(mut phrases: Phrases, clean: &str) -> usize {
        for (i, byte) in clean.bytes().enumerate() {
            if !phrases.push_bytes(&[byte]).unwrap().is_empty() {
                return i + 1;
            }
        }
        assert!(!phrases.finish().unwrap().is_empty());
        clean.len()
    }
    let lines = include_str!("../../../../app/sovits/tests/data/lines.txt");
    let observed: Vec<_> = lines
        .lines()
        .map(|text| {
            let clean = Phrases::prepare(text, None, &Lexicon::default());
            (
                clean.len(),
                first(Phrases::default(), &clean),
                first(Phrases::with_clauses(24), &clean),
            )
        })
        .collect();
    assert_eq!(
        observed,
        [
            (54, 27, 27),
            (61, 23, 23),
            (59, 59, 59),
            (70, 70, 49),
            (33, 9, 9),
            (206, 114, 38)
        ]
    );
}
