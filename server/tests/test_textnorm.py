from kafkatts.textnorm import Lexicon, LexiconFile, normalize, split_sentences, strip_wow_markup

LEX = Lexicon.parse("""
# comment
Yourname = Your Name
brb = be right back
on my way = omw test     # several words on the left
lol =
""")


def test_a_name_is_replaced_whole_word_any_case():
    assert normalize("Hi Yourname, how are you?", LEX) == "Hi Your Name, how are you?"
    assert normalize("YOURNAME!", LEX) == "Your Name!"
    assert normalize("Yourname's sword", LEX) == "Your Name's sword"
    assert normalize("Yournameland is far", LEX) == "Yournameland is far"


def test_lexicon_multiword_and_empty_replacement():
    assert normalize("brb, on  my way", LEX) == "be right back, omw test"
    assert normalize("that was funny lol", LEX) == "that was funny"


def test_item_links_colours_and_textures():
    line = "|cffa335ee|Hitem:19019::::::::60:::::|h[Thunderfury, Blessed Blade of the Windseeker]|h|r anyone?"
    assert normalize(line) == "Thunderfury, Blessed Blade of the Windseeker anyone?"
    assert normalize("need |TInterface\\Icons\\INV_Misc_Coin_01:0|t gold") == "need gold"
    assert normalize("|cnPURE_GREEN_COLOR:green|r text") == "green text"


def test_raid_markers_are_named():
    assert normalize("kill {rt8} then {star}") == "kill skull then star"
    assert normalize("{x} first") == "cross first"
    assert normalize("{unknown} ok") == "ok"


def test_speaker_code_is_dropped():
    assert strip_wow_markup("{sp:3} hello").strip() == "hello"


def test_tidy_repeats_urls_emoticons():
    assert normalize("noooooo way!!!!") == "noo way!"
    assert normalize("what?!?!") == "what?"
    assert normalize("wait.....") == "wait..."
    assert normalize("see https://example.com/x?y=1 now") == "see a link now"
    assert normalize("nice :) <3 :D") == "nice"


def test_words_and_numbers_that_look_like_emoticons_stay():
    assert normalize("I need XP to level") == "I need XP to level"
    assert normalize("hit level 83 today, x3 stacks") == "hit level 83 today, x3 stacks"
    assert normalize("pick option 8) then go") == "pick option 8) then go"
    assert normalize("Diablo III and Civilization VIII, AAA games") == "Diablo III and Civilization VIII, AAA games"
    assert normalize("NOOOOO way lol xD") == "NOO way lol"
    assert normalize("ok :P fine ;-) =D") == "ok fine"


def test_nothing_sayable_is_silent():
    assert normalize("!!! ???") == ""
    assert normalize("   ") == ""
    assert normalize(":)") == ""


def test_long_text_is_capped():
    assert len(normalize("word " * 400, max_chars=100)) <= 100


def test_split_sentences_merges_short_and_breaks_long():
    assert split_sentences("Hi. How are you doing today, friend? Good.") == [
        "Hi. How are you doing today, friend? Good."]
    parts = split_sentences("This is the first sentence of some length. And this is the second one here.")
    assert parts == ["This is the first sentence of some length.", "And this is the second one here."]
    long = ", ".join(["a fairly long clause of words"] * 12)
    pieces = split_sentences(long, max_chars=180)
    assert all(len(p) <= 180 for p in pieces) and len(pieces) > 1
    assert " ".join(pieces).replace("  ", " ") == long
    assert split_sentences("") == []


def test_lexicon_file_reloads(tmp_path):
    path = tmp_path / "lexicon.txt"
    path.write_text("Yourname = Your Name\n", encoding="utf-8")
    lexicon = LexiconFile(path)
    assert lexicon.get().apply("Yourname") == "Your Name"
    import os
    path.write_text("Yourname = Player\n", encoding="utf-8")
    os.utime(path, (1_900_000_000, 1_900_000_000))
    assert lexicon.get().apply("Yourname") == "Player"
    assert LexiconFile(tmp_path / "missing.txt").get().apply("Yourname") == "Yourname"


def test_shipped_lexicon_parses():
    from pathlib import Path
    lexicon = LexiconFile(Path(__file__).resolve().parents[1] / "lexicon.txt").get()
    assert lexicon.apply("Yourname said brb") == "Yourname said be right back"
    assert lexicon.apply("GG everyone, see you tomorrow.") == "good game everyone, see you tomorrow."


def test_lexicon_file_saved_as_ansi_or_unicode(tmp_path):
    # Notepad's "ANSI" (Windows-1252) and "Unicode" (UTF-16) both work, and an accented WoW name too.
    path = tmp_path / "lexicon.txt"
    for encoding in ("cp1252", "utf-16"):
        path.write_bytes("Caf\u00e9 = Caffay\nYourname = Your Name\n".encode(encoding))
        lex = LexiconFile(path).get()
        assert lex.apply("Caf\u00e9 and Yourname") == "Caffay and Your Name", encoding


def test_the_shared_lines_are_cleaned_as_the_rust_supervisor_cleans_them():
    """tests/textnorm_vectors.json: every voice gets the line as the supervisor cleaned it (one lexicon for
    every model), and the Rust supervisor cleans it with app/core/src/server/textnorm.rs, which reads the same
    file in its tests. A line here that the two clean differently is a line two voices would say differently."""
    import json
    from pathlib import Path
    data = json.loads((Path(__file__).parent / "textnorm_vectors.json").read_text(encoding="utf-8"))
    lexicon = Lexicon.parse(data["lexicon"])
    assert len(data["cases"]) >= 20
    for text, said in data["cases"]:
        assert normalize(text, lexicon) == said, text


def test_an_engines_own_text_rules():
    """engine.json "text_rules" (docs/ADD_AN_ENGINE.md): what the owner's GPT-SoVITS trial found reads best,
    on top of lexicon.txt, for that engine only."""
    from kafkatts.textnorm import apply_text_rules, plain_punctuation, spell_initials
    assert spell_initials("LGD won, then GDKP.") == "L G D, won, then G D K P."
    assert spell_initials("XIV and III stay, LGD's pet stays, I stay") == "XIV and III stay, LGD's pet stays, I stay"
    assert plain_punctuation("Wait... what?! Meet in the break room - now: 3:30; ok (really)") == \
        "Wait. what. Meet in the break room, now, 3:30, ok really"
    assert plain_punctuation("2.5 or 1,000? a, , b ,. c") == "2.5 or 1,000. a, b. c"
    assert apply_text_rules("LGD: go!", ["plain_punctuation", "initials"]) == "L G D, go."  # always this order
    assert apply_text_rules("LGD: go!", ["split_at_periods"]) == "LGD: go!"
    assert apply_text_rules("LGD: go!", []) == "LGD: go!"


def own_voice(line, words):
    """As httpd.Service.speak does for a voice with its own word list and all three rules, sentence by sentence."""
    from kafkatts.textnorm import TEXT_RULES, apply_text_rules
    line = " ".join(Lexicon.parse(words).apply(line).split())
    return split_sentences(apply_text_rules(line, tuple(TEXT_RULES)), min_chars=0)


def test_a_voice_of_its_own_gets_the_same_sentences_in_rust():
    """tests/voice_vectors.json, which app/core/src/server/textnorm.rs reads in its tests too."""
    import json
    from pathlib import Path
    data = json.loads((Path(__file__).parent / "voice_vectors.json").read_text(encoding="utf-8"))
    assert len(data["sentences"]) >= 20
    for line, said in data["sentences"]:
        assert own_voice(line, data["words"]) == said, line
