# A text reader on the NPU: assessment

Reading is where the time goes: Tesseract needs about 200 ms for a full screen of 54 lines, finding the lines about 20 ms on the
NPU. This is the state of things before building anything (2026-12-22). Only model cards, file lists and one dictionary file
were read; no weights were downloaded and none was run.

The bar: a reader replaces Tesseract only if it gets at least as many marked letters right on our screens (98.88 % of 2757
at 2880×1800, 98.79 % of 3387 at 2560×1600).

## Candidates

| Model | Licence | Size | Tone marks | Verdict |
|---|---|---|---|---|
| [latin_PP-OCRv5_mobile_rec](https://huggingface.co/PaddlePaddle/latin_PP-OCRv5_mobile_rec) | Apache-2.0 | 8 MB ONNX | **Cannot write them.** Of 48 Vietnamese letters checked, 45 are missing from its [dictionary](https://raw.githubusercontent.com/PaddlePaddle/PaddleOCR/main/ppocr/utils/dict/ppocrv5_latin_dict.txt) (all with a hook, a dot below or two marks) | only as a base for training |
| [PP-OCRv5-mobile-rec-vi](https://huggingface.co/vphuc/pp-ocrv5-mobile-rec-vi) | Apache-2.0, behind a login | 8 MB, Paddle format | Trained on 829 lines from exam papers. Its card gives 23 % of lines without an error, and figures that contradict each other | far too weak |
| [tre-ocr](https://huggingface.co/ternlabs/tre-ocr) | Apache-2.0 | 55 MB archive | Trained on scanned stock-exchange filings; the card has no checked figure for tone marks | unproven; larger |
| [VieSVTR v7](https://huggingface.co/ngocthua830/viesvtr) | **CC BY-NC 4.0** | about 31 MB, ONNX | All Vietnamese letters, 3.1 M training lines. Character errors 1.6 % on receipts and 6.1 % on photographs, by its own card; no figure for screens or for tone marks | best on paper; non-commercial, so it cannot be shipped under the GPL |
| [SenOCR-Vi](https://huggingface.co/VietAlphaLabs/SenOCR-Vi) | Apache-2.0 | 3.8 GB | a language model that sees | wrong size |

**No model found is both free to ship and shown to keep tone marks.**

## What the NPU would need

- **PP-OCR mobile readers** (input 48 px high, CTC output). The convolutions are the kind the detector uses, and `ops::cnn` has
  them, but strides differ between height and width, which the planner does not have. The two attention blocks in
  the neck (matrix products of activations, softmax, layer normalisation) do not exist in `ops::cnn`; they could run on the CPU.
- **VieSVTR** (input 64 px high): the same, with three attention blocks in place of two.
- Lines have different widths and a design has one shape: two or three widths, or lines laid end to end in strips.

This is from the cards and the published descriptions of the architecture; the exact operator list needs the ONNX file.

## Expected time per line: an estimate, not a measurement

A network cannot need more multiplications than its parameters times the positions they are used at. For the 8 MB model (2 M
parameters) and a line of 48×500 px that is at most about 1.5 billion. The detector gets about 550 billion a second out
of the eight columns. So **at most about 3 ms a line**, probably under 1 ms, against 3–4 ms a line of Tesseract on eight
threads. For VieSVTR the bound is about four to five times higher. A full screen would mean tens of dispatches, all of which have to
fit between those of the microphone.

## Recommendation

1. Keep Tesseract for now.
2. The way with a clear licence is to train the 8 MB Latin model further: its dictionary extended by the missing letters, on lines
   drawn with the fonts of real desktops, which needs no foreign data. Training is offline work, not part of the
   program. Our bench then decides.
3. Before that, a cheap check of whether such a network can reach 98.9 % at all: VieSVTR on our bench, on the CPU, for testing
   only. That needs the owner's yes to a 31 MB download from Hugging Face.
