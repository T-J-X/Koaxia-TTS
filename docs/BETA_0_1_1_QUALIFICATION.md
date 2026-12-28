# Beta 0.1.1 deterministic qualification candidate

This is a private trial path, not automatic-update eligibility, release approval,
voice pin replacement or permission to publish. The legacy `sovits-v2pro.sha256`
manifest and legacy export remain the default. Only the manual `kit.yml` flag
`beta_qualification_v1=true`, on exact reviewed signed main or dedicated review branch SHA, with internal version
`0.100.1`, `dry_run=true`, channel `alpha` and `small_update=false`, selects this
candidate. Use no `kit-*` Beta release tag. Manual opt-in policy remains
`beta-v0.1.1`, a separate decision after all gates and packaging verification.

## Paired source evidence

Experimental PR #199 signed commit dfa0106c25910419b9ee671352ba760043d0f0da,
tree 494b43b2980e2de0d18b912aa2b238878ed55fb9; exact candidate tree
 a24ce449ec49e89ee2b4419d5f41cb0b9bd679bb, based on
46c7a0bd3849eaafc7b4d6590810b3f5998a27a2. Frozen arithmetic blob
3750a282ed687e039b61f6be9b737d704ff86f57 (SHA256
 a0a3dbf0738a63c93aaa629b6dff2d3fca1606aed644cf7c65f8e18c845ee0fc).
AMD GitHub run 52129172132, artifact 17983189577 SHA256
40a3c1205d2df2bb03e29d0a3f25fbdf8672fce6364bf604de1f53b2fdf866e1.
AMD receipt SHA256 d1a608c72ccd8808f36621798c098c701174a03fbb15b5ae1e614442d1e7ee13;
manifest 22851f887043970681803d881469c3061c2bdefec02bb788170cfa8813d46d0e.
Intel receipt SHA256 c4d4441d478a7ba752e197dde1337b64ac9400d8f8658e777ac0eda394407e2f;
paired comparison 15198c06b00f589c94ed6ec283ec562737998f37bdf34d122d13fd1208cd8746.
All 20 output hashes and sizes match exactly; 19 match legacy, only `voice.json`
changes to SHA256 82ec26e0e75c7d7e48f532c8572cee5f9b861deacb81d4915103c2eaadc05d5a
(21840 bytes); GE digest a4ddcedeefac0adc59c1d7b4dea9eaf6f6a0e56a405344f331da8dbfb827a2d4.
35 graph checks passed on both. Objective A/B max difference one PCM LSB; owner
listened to four blind clips and said all sounded good. 10 timing repeats per voice/line were measured; the prior outlier did not recur. Combined candidate RTF increased approximately 0.9% and first-sound median approximately 3.4%. Absolute speed against the target remains a separate gate.

## Next trial

Review and sign source first. On a dedicated `review/beta-0.1.1-qualification-*` branch, use the above workflow
inputs plus expected_commit equal to full signed SHA. Verify the full native
artifact, separate private small fixture and native-lifecycle on that exact run.
Retain exact output receipts and source artifact provenance for owner review.
The candidate manifest is separate and strict, not a relaxed legacy comparison.
No new gates are waived: target speed, owner personal voice/WoW checks, rollback,
licences, security, package integrity and final manual release approval remain.
After review and integration, rerun on exact signed main; final staging requires main as before. No direct download/install or staging is authorized by this source candidate.
