"""What the Python packages behind GPT-SoVITS's English front end give for fixed inputs, for the Rust port's tests.

    python -I tools/sovits_text_cases.py app/sovits/tests/data/english_packages.json

The port (`app/sovits/src/text`) replaces four packages: inflect (number words), nltk's TweetTokenizer, wordsegment and
g2p_en's network for unknown words; and Python's `unicodedata`, for accented letters. `app/sovits/tests/packages.rs` holds it to this file. For words with two readings
GPT-SoVITS asks nltk's part-of-speech tagger, which the port replaces with a rule of thumb; the file has the right
reading and the tagger's of each, so the test can score both. Needs the four packages and nltk's
`averaged_perceptron_tagger_eng` and `cmudict` data. Nothing of GPT-SoVITS is used.
"""

from __future__ import annotations

import json
import random
import re
import sys
import unicodedata
from pathlib import Path

# Names and chat words no dictionary has.
WORDS = """
azeroth stormwind orgrimmar undercity thunderbluff darnassus ironforge gnomeregan silvermoon exodar dalaran shattrath
northrend outland pandaria draenor argus zandalar dragonflight thrall sylvanas illidan arthas jaina anduin garrosh
varian khadgar gul'dan kil'jaeden archimonde sargeras deathwing nefarian onyxia ragnaros hakkar kel'thuzad malfurion
tyrande velen magni gallywix baine lor'themar alleria turalyon uther medivh nozdormu ysera alexstrasza kalecgos
deadmines scholomance stratholme naxxramas karazhan ulduar icecrown molten blackrock zulgurub ahnqiraj maraudon
stranglethorn westfall duskwood elwynn hillsbrad arathi tanaris ungoro silithus winterspring felwood ashenvale
murloc gnoll kobold tauren draenei worgen goblin pandaren vulpera mechagnome dracthyr nightborne highmountain
hearthstone flightpath battleground raidfinder transmog mythicplus addon addons macro cooldowns debuff debuffs
dispel dispels interrupts lockout lockouts respec respeccing wipefest pugging griefing ganked ganking noob noobs
newb pwned rekt afk brb omw gtg lfg lfm wtb wts wtt dps aoe dot dots hots cc'd buffed nerfed nerf overnerfed
strat strats kiting tanked offtank offspec mainhand offhand trinket trinkets enchanter alchemist's jewelcrafting
leatherworking blacksmithing skyriding dragonriding warbands worldsoul hallowfall azjkahet khazalgar siren's
trailblazer trailblazers stellaron kafka blade silverwolf firefly himeko welt pompom herta jarilo xianzhou luofu
penacony belobog astral aeon nihility elio koaxia ficker jingliu bronya seele gepard serval natasha
omg lmao lmfao rofl stfu idk imo imho tbh smh fml yolo thx pls plz ggwp ezpz sheesh yeet yeeted bruh sus simp
discord twitch streamer streamers youtube emote emotes lagging ping rubberbanding disconnected hotfix hotfixes
xqzw brrrr aaaaah zzzz hmmmm nooooo yesss loooool grrr tsk psst shhh ugh meh nah yup nope
""".split()

LINES = [
    "Hello there, Trailblazer. Shall we take a little walk?", "Don't stand in the fire... please!",
    "wait . . . what was that", "OMG!!!!! We did it!!!!", "well-known rock-'n'-roll never-ending story",
    "I'm sure they're y'all's friends' friends", "'tis but a scratch", "- item one - item two", "--- the end ---",
    "a-b a- -b b-c-d", "What?! No way?!!", "so,this,has,no,spaces", "He said 'hello there' and left.", "Mr. Smith's cat's",
    "One,two , three", "rock 'n' roll", "...and then", "e", "I", "A cat. a dog.", "x-ray X-ray", "it's-a me",
    "Oh , no . Not again !", "ends with a dash-", "'", "...", "? ! . ,", "can't won't shan't 'cause", "o'clock",
    "Kel'Thuzad and Gul'dan's plan", "ding ding ding,,,,,, level up", "hm.... .. . ....", "so--so--so", "no-one's-land",
    "LF tank and healer, then G T G", "stop. right. there.", "bring potions,food,and flasks!", "good game-well played",
    # What nltk takes for a web address, which the normaliser makes of patch 11.0.5, "2.whisper" and lvl.80.
    "Updated for patch eleven point zero.five today.", "two.whisper me", "lvl.eighty", "see wowhead.com, please",
    "www.wowhead.com", "e.g.this", "a.b.c", "x.yy", "one.two.three.four", "well-known.site-name.org now",
    "wait.what", "zero.five.", "no.-way", "it's.fine", "yes.no's",
]

# Lines a player might write, each with a word g2p_en has two readings for ("live" and "lead", say, have one there).
# {word+} is said with the table's first reading (the verb's, but the noun's for "content" and the adjective's for
# "complex"), {word-} with the second.
HOMOGRAPHS = """
I will {read+} the book tonight.|Have you {read-} the guide?|I {read-} it yesterday.|Can you {read+} the quest text?
Please {read+} the rules before the raid.|She {read-} the letter and left.|You should {read+} it again.
{Close+} the door.|Stay {close-} to me.|We are {close-} to the boss.|Don't {close+} the portal.|That was a {close-} fight.
I {use+} a bow.|What's the {use-}?|You can {use+} my flask.|Never {use+} that spell.|It has no {use-} here.
Did you {use+} your trinket?|{Use+} the healing potion now.
I have a {present-} for you.|Nobody is {present-}.|Let me {present+} our new guild master.|At the {present-} time we wait.
I {object+} to this plan.|What is that {object-}?|Click the {object-} in the corner.
Set a new {record-}.|They {record+} every raid.|I want to {record+} this.|That is our best {record-}.
The {desert-} is hot.|Don't {desert+} us now.|We crossed the {desert-} at night.
I {refuse+} to go.|You can't {refuse+} the duel.|They {refuse+} to help.
{Permit+} me to explain.|Do you have a {permit-}?|The guards don't {permit+} it.
What a {rebel-}.|They {rebel+} against the king.|We should {rebel+} now.
The {suspect-} ran away.|I {suspect+} he is a spy.|We {suspect+} a trap.
Join the {project-}.|They {project+} a big loss.|How is the {project-} going?
We need a {contract-}.|Sign the {contract-} first.|They {contract+} the plague.
No {conflict-}, please.|Those two addons {conflict+}.
Make some {progress-}.|We {progress+} slowly.|That was good {progress-}.
Here is the {content+}.|Are you {content-} with that?|New {content+} comes out today.
My {excuse-} is bad.|{Excuse+} me, where is the inn?|That is no {excuse-}.
A big {increase-} in damage.|We must {increase+} our damage.|Does it {increase+} crit?
Drop the {subject-}.|What {subject-} do you like?|They {subject+} him to a trial.
That's {perfect-}.|A {perfect-} pull.|Let me {perfect+} this build.
We {protest+}.|There is a {protest-} in the city.
{Separate+} the adds.|They are {separate-} groups.|We need {separate-} loot.
He was {upset+}.|Don't {upset+} the boss.|I am so {upset+}.
Give me an {estimate-}.|I {estimate+} two minutes.
I got an {invite-}.|Please {invite+} me.|Send me an {invite-}.|Can you {invite+} my friend?
We {produce+} potions.|Fresh {produce-} for sale.
It is a {complex+} fight.|The {complex-} is huge.|This quest is {complex+}.
{House-} rules.|My {house-} is in Elwynn.
What an {insult-}.|Don't {insult+} me.
The {impact-} was huge.|How does that {impact+} us?
{Use+} Heroism on pull.|Is there any {use-} for this mount?|We {use+} voice chat.|What do you {use+} for tanking?
The shop will {close+} soon.|Are we {close-}?|{Close-} one!|Please {close+} your eyes.|Too {close-} for comfort.
He is {close-} behind you.|Come {closer-}.|Take a {closer-} look.
Did he {read+} my message?|I have {read-} every book.|Can't {read+} it from here.|Nobody {read-} the tooltip.
Is there a {record-} of it?|New server {record-}!|{Record+} this for me.
Please {escort+} the caravan.|The {escort-} quest is bugged.|We found an {exploit-}.|Don't {exploit+} that bug.
Our {allies-} are here.|{Allies-} incoming!|I {recall+} that day.|I will {transfer+} servers.|The {transfer-} is done.
{Increase+} the volume.|There's an {increase-} in lag.|The main {suspect-} is gone.
{Progress-} is slow tonight.|How much {progress-} did we make?|I {object+}!|Any {object-} nearby?
{Content+} drought again.|She seems {content-}.|It's not {perfect-} but it works.|That's a {complex+} rotation.
They {protest+} the nerf.|The {protest-} begins at dawn.|{Refuse+} the summon.|{Separate-} groups, please.
He can {insult+} you all day.|It had no {impact-}.|Will it {impact+} my score?
{Invite+} Thrall.|He will {invite+} you.|{Invite+} me pls.|My {estimate-} was wrong.
I {used+} my trinket.|I {used-} to raid.|I'm {used-} to it.|It was {used+} twice.|I {learned-} a new recipe.
"""


def numbers() -> dict:
    import inflect

    engine = inflect.engine()
    rng = random.Random(20261223)
    whole = [*range(0, 131), 200, 201, 300, 342, 999, 1000, 1001, 1010, 1100, 3000, 3001, 9999, 10000, 12345, 20000, 100000,
             100001, 110000, 999999, 1000000, 1000001, 1234567, 10**9, 10**9 + 1, 2 * 10**12 + 345, 10**15]
    whole += [rng.randrange(10**rng.randrange(3, 16)) for _ in range(60)]
    years = [1001, 1066, 1100, 1492, 1800, 1905, 1999, 2010, 2011, 2024, 2099, 2100, 2905, 2999]
    return {
        # expend.py's three uses: plain numbers without "and", clock and money with it, and years by pairs of digits.
        "plain": [[str(n), engine.number_to_words(n, andword="")] for n in whole],
        "with_and": [[str(n), engine.number_to_words(n)] for n in whole],
        "pairs": [[str(n), engine.number_to_words(n, andword="", zero="oh", group=2).replace(", ", " ")] for n in years],
        "ordinal_suffix": [[str(n), engine.ordinal(str(n))] for n in whole[:131] + [211, 1012, 1013, 1021, 2003]],
        "ordinal_words": [[str(n), engine.ordinal(engine.number_to_words(n))] for n in whole],
        "ordinal_from_digits": [[f"{n}{s}", engine.number_to_words(f"{n}{s}")] for n, s in
                                [(1, "st"), (2, "nd"), (3, "rd"), (4, "th"), (11, "th"), (12, "th"), (20, "th"), (21, "st"),
                                 (33, "rd"), (100, "th"), (101, "st"), (250, "th"), (1000, "th"), (1022, "nd")]],
    }


def accented() -> dict:
    """Every character that comes to one ASCII letter once its marks are dropped, by that letter."""
    out = {}
    for c in map(chr, [*range(0xA0, 0xD800), *range(0xE000, 0x110000)]):
        plain = "".join(x for x in unicodedata.normalize("NFD", c) if unicodedata.category(x) != "Mn")
        if len(plain) == 1 and plain.isascii() and plain.isalpha():
            out[plain] = out.get(plain, "") + c
    return dict(sorted(out.items()))


def homographs() -> list:
    """[line, the word's place among the tokens, its table entry's part of speech, whether the entry's first reading is
    the right one, whether it is the tagger's]"""
    from g2p_en import G2p
    from nltk import pos_tag
    from nltk.tokenize import TweetTokenizer

    readings = G2p().homograph2features
    # GPT-SoVITS's two additions.
    readings["read"] = (["R", "IY1", "D"], ["R", "EH1", "D"], "VBP")
    readings["complex"] = (None, None, "JJ")
    out = []
    for marked in re.split(r"[|\n]", HOMOGRAPHS.strip()):
        word, right = re.search(r"\{(\w+)([+-])\}", marked).groups()
        line = re.sub(r"\{(\w+)[+-]\}", r"\1", marked)
        tokens = TweetTokenizer().tokenize(line)
        at = tokens.index(word)
        tag, first = pos_tag(tokens)[at][1], readings[word.lower()][2]
        tagged = tag.startswith(first) or (len(tag) < len(first) and first.startswith(tag))
        out.append([line, at, first, right == "+", tagged])
    return out


def main() -> int:
    import wordsegment
    from g2p_en import G2p
    from nltk.tokenize import TweetTokenizer

    wordsegment.load()
    g2p, tokenize = G2p(), TweetTokenizer().tokenize
    cases = {
        "inflect": numbers(),
        "tweet_tokenizer": [[line, tokenize(line)] for line in LINES],
        "wordsegment": [[w, wordsegment.segment(w)] for w in WORDS],
        "g2p_en": [[w, " ".join(g2p.predict(w))] for w in WORDS],
        "homographs": homographs(),
        "unicodedata": accented(),
    }
    def dump(v):
        return json.dumps(v, ensure_ascii=False)

    rows = ",\n".join(f" {dump(k)}: " + (dump(v) if isinstance(v, list) else
                      "{\n" + ",\n".join(f"  {dump(a)}: {dump(b)}" for a, b in v.items()) + "}")
                      for k, v in cases.items())
    Path(sys.argv[1]).write_text("{\n" + rows + "\n}\n", encoding="utf-8", newline="\n")
    print({k: len(v) if isinstance(v, list) else sum(map(len, v.values())) for k, v in cases.items()})
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
