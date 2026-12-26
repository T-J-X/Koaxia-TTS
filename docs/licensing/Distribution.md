# Which files may go into a build?

The source proposal in [LICENSE.md](../../LICENSE.md) is a separate owner decision (D5).
It offers people using the original code a choice. One licence suffices. MIT requires retention of its
notice. Apache-2.0 includes a patent grant and conditions for changes, attribution and notices.
See the [SPDX expression rules](https://spdx.github.io/spdx-spec/v2.3.1/SPDX-license-expressions/),
[MIT text](https://spdx.org/licenses/MIT.html) and [Apache text](https://www.apache.org/licenses/LICENSE-2.0.txt).
The two texts here are for review. A draft is no evidence that the project has a licence.

Before adopting the proposal, check ownership of the contributions and any code carried over from
elsewhere. If this is the choice, remove the draft warning, rename “Proposed terms” to “Terms”, replace
this paragraph and the provisional wording above, and record D5 in the decisions log. Include the scope
and both texts in the kit. A change to which voice ships is a separate decision (D1).

## Distribution review

Use the exact files going into the build. A URL or the name of a licence alone does not supply the required texts.

| Part | Evidence to keep with the build |
| --- | --- |
| App, bridge and helper | An inventory of the release dependencies for each Windows target, including static code, the standard library, generated code where applicable, their full terms and notices. Include bundled web assets. Keep build-only dependencies separate. |
| Fonts and icons | The OFL 1.1 notices for Geist (including Geist Mono), Sora, Exo 2 and JetBrains Mono. The Phosphor MIT notice for the icon masks. Check the embedded copies and the installer. |
| Microsoft components | The exact ONNX Runtime licence and third-party notices, both DirectML files, and the applicable Visual C++ redistribution terms. Use the unmodified, verified redistributable. Check any WebView2 loader and bootstrapper independently. |
| GPT-SoVITS | The pinned source and weight revisions, their licences, the conversion and modification notices, and separate clearance for the reference used to make the voice. A repository's source licence does not clear every weight or recording. |
| English front end | CMUdict, the English dictionaries and symbols, g2p_en and wordsegment. Preserve the data sources' terms as well as the programs' terms, including the origin of the word counts. |
| Backup | Record permission to distribute the specific Kafka-Piper model, its settings and its source material. The existing [model note](../../piper/README.md) is provenance. It does not grant permission. |
| Phoneme helper | GPL-3.0-or-later for the separate helper. Include the GPL, all applicable data and library notices, the exact corresponding source and scripts needed to build it. Make that source available beside every binary distribution, including updates. |
| Pictures, branding, performances and models | Review the applicable terms with the rights holders. Exclude private checkpoints, training material, listening takes and owner-specific voice files from the public build. |
| Earlier Alpha kits | Use the actual Python, wheel, voice and runtime inventory for that kit, including engines installed later. The smaller native inventory cannot stand in for it. |

The release check should fail for missing, extra or changed payloads, missing licence texts or missing source.
Keep proof of redistribution permission with the owner, outside the public repository if it contains personal
or confidential details. Missing permissions, unsigned owner decisions and unanswered distribution questions
remain release blockers even when the file checks pass.
