# Wherezit

Ask your Mac where the button is.

[![An arrow from Wherezit pointing at Appearance in System Settings](docs/demo.jpg)](https://mcaupybugs.github.io/wherezit/)

Hold the right ⌘ key, ask how to do something in the app you're using, and let go. An arrow lands on what to click, and after each click it moves to the next step. It is free, and your screen and voice never leave your Mac.

**[Try some questions on the website](https://mcaupybugs.github.io/wherezit/)**

## Install

You need a Mac with an Apple chip and macOS 14 or later.

```bash
curl -fsSL https://raw.githubusercontent.com/mcaupybugs/wherezit/main/install.sh | bash
```

When it first opens, Wherezit asks for three permissions and downloads its models (3.2 GB). Run the same command again to update. macOS then asks for the permissions again, because it ties them to one exact build.

### Why a script?

Signing an app so that it opens without a warning costs money every year, and Wherezit is free. The script downloads the app from this repository's [releases](https://github.com/mcaupybugs/wherezit/releases), checks it against the published checksums and puts it in Applications. Read [install.sh](install.sh) first if you like.

## Use it

- **Ask out loud:** hold right ⌘ while you talk. You can ask about the app in front, the Dock, or the icons at the right of the menu bar.
- **Type instead:** choose Ask… from its menu bar icon.
- **Hide the arrow:** press Escape, or click anywhere else.
- **Pause:** choose Pause from its menu, and it ignores right ⌘.

## What to expect

`tests/questions.json` has 60 questions about System Settings, Finder, VS Code, Chrome and Claude. Wherezit gets 51 right, including 20 of the 22 kept aside while building it.

- An answer takes 1 to 2.5 seconds on an M2 Mac mini. The first question about a busy window can take around 10.
- When it's wrong, the arrow lands on the wrong thing. It never clicks for you.
- It often misses buttons that are only an icon, if the app hasn't given them a name.
- It understands English only.
- It uses about 3 GB of memory while open, and has only been run on a Mac with 16 GB.
- Retina screens and second monitors haven't been tested yet.

## How it works

```
screenshot of the app
   ├─ Accessibility   exact boxes and names, where the app gives them
   ├─ Apple Vision    text, word by word
   └─ Icon detector   anything that looks clickable
          │
          ▼
   one list, plus what's inside the closed menus
          │
          ▼
   Qwen3.5 4B picks a name from the list
          │
          ▼
   arrow
```

The model never gives a position. A grammar limits its answer to names on the list, and code looks up where that name is. It reads the screen while you are still talking, so most of the work is done when you let go.

macOS also says what closed menus hold. The model can pick `File menu > New Folder` at once, and the second arrow appears as soon as the menu opens, without asking the model again.

After any other click it looks again and asks what comes next. It stops when the model says it's done, when it would repeat a click, or after 8 steps.

## Privacy

Wherezit goes online once, to download its models. Screenshots stay in memory and are never saved. What it heard and picked since you last opened it is in `~/Library/Logs/Wherezit.log`.

## Uninstall

Drag Wherezit from Applications to the Bin, then delete `~/Library/Application Support/com.mcaupybugs.wherezit` to remove the models.

## Build it yourself

Install Xcode's command line tools, CMake and Rust. Then:

```bash
./get-detector.sh
cargo test --release
./package.sh
```

The app lands in `dist/`. From a terminal you can also run single steps:

```bash
cargo run --release -- ask "How do I make a new folder?" --app Finder
cargo run --release -- targets --app Finder     # saves everything it found to out/
cargo run --release -- point "File" --app Finder
```

Set `WHEREZIT_MODELS` to keep the models in another folder. `cargo run --release --example score` runs the questions, but needs screens saved with `targets`. Mine show my own desktop, so they aren't in the repository.

## Built on

- [Qwen3.5 4B](https://huggingface.co/unsloth/Qwen3.5-4B-GGUF) (Apache 2.0), which picks what to click, run by [llama.cpp](https://github.com/ggml-org/llama.cpp)
- [Parakeet](https://huggingface.co/handy-computer/parakeet-unified-en-0.6b-gguf) by NVIDIA, which turns speech into text
- [OmniParser's icon_detect_v3](https://huggingface.co/microsoft/OmniParser-v2.0) by Microsoft (MIT), which finds icons, converted to Core ML by `tools/convert_detector.py`

## Licence

[MIT](LICENSE)
