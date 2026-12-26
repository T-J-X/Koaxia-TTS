# Kafka backup voice

Koaxia uses this voice on the CPU while GPT-SoVITS starts and when it cannot begin a line.
The Rust backup process runs the model through ONNX Runtime. A separate GPL program,
`phonemes/koaxia-phonemes.exe`, turns the text into phonemes. See `phonemes/COPYING`
and `notices/Distribution.txt` for the licence and corresponding source information.

`en_US-kafka-medium.onnx` and `en_US-kafka-medium.onnx.json` come from the Kafka-Piper
project at `8daf16e`. That model was fine-tuned on lines generated with Qwen3-TTS.
It uses epoch 252, 22,050 Hz audio, US English (`en-us`), a length scale of 1.07,
a noise scale of 0.667 and a noise width of 0.8.

This description identifies the files and how Koaxia uses them. It grants no rights
to redistribute the model, recordings or voice.
