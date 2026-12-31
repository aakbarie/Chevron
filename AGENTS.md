# Instructions for Coding Agents

These are for every agent that works on Chevron. Agents read them before they start, so add what they should know here.

Chevron is a code editor for R and Python, written in Rust with egui, in which people and agents work together. `README.md` describes what it does.

## How to build and test

- Build with `cargo build`, only inside this folder. Build output belongs in `target`.
- `cargo test --workspace` has to pass. Tests that start real programs are left out unless somebody asks for them.
- `cargo check --target x86_64-unknown-linux-gnu --workspace --all-targets` shows whether the code still fits Linux.
- GitHub runs the tests on Windows and Linux for every pull request, and again when it is merged. Look at both, because paths, programs and line ends differ there.
- Give everything you build a name that says what it is. Security software reports programs with names like `b.exe`.

## How the code is written

- Each file begins with one sentence on what it is for. The page itself is in a file that ends with `_view.rs`.
- Drawing never waits for files, programs or the network. `App::job` and `App::quietly` do that in the background and answer with an `Event`.
- Clicks are collected while drawing and done afterwards, as `Action`.
- Whatever leaves this computer goes through the library in `dataflow`. Nothing goes to an agent, a server or a service around it.
- `App::decide` is the only way in which a proposed change is saved, and only a click of the user starts it.
- Code that an agent wrote runs only for tests, and on a Mac only in the room of `src/locked.rs`. After it ran in a folder, Chevron doesn't write there any more: a link may lead somewhere else. Each run gets a new copy.
- What happens is written into the audit log. `src/audited.rs` says for each kind of `Event` what that is, or why it is nothing. Never write down passwords, keys, or what code prints.
- Comments say why, in plain words. Names are whole words.

## How it looks

- Type does the work: size, weight and space instead of boxes, badges and lines.
- One blue button at a time, for the step that most people take next.
- Colours are soft, and only as strong as what they say matters. `src/theme.rs` has the rules, and tests hold the colours to them.
- Words on the screen are short, name what happens, and don't blame anybody.
- Every button has a name for screen readers, and everything works from the keyboard and in a narrow window.

## The README and the user guide are part of the work

A change is finished when both are right again. Propose the code and the text together, for the same task.

- `README.md` is for people who want to know exactly what Chevron does, or who work on it.
- `docs/user-guide.md` is for people who use Chevron and never see its code.
- Before you finish, compare both with what you changed: names on the screen, files, commands, the order of steps, and pictures. If nothing has to change, say so in one sentence.
- Describe only what exists, and say what has not been tested.

## How to write the guide

- Write for someone who does not know Chevron. Say “you”, and use short sentences and everyday words.
- Give each thing that people want to do a section of its own, with a heading that says exactly what.
- Number the steps, with one action in each. Say where first, then what to do, then what they see.
- Write names on the screen in **bold**, exactly as they appear there, and nothing else. A test compares them with the code.
- Give the keys for Windows and Linux first, then those for a Mac in brackets: Ctrl+S (Cmd+S on a Mac).
- Agents read the guide too, one section at a time, with the tool `how_to_use_chevron`. So each section has to make sense by itself. The program contains the guide, so build it again after a change.
- Add a new section to the contents, and a new command to the table in “Commands and shortcuts”. Tests look for both.
- Pictures show made-up data, and no folder or name of a real person. Take all of them with the feature `shot`, then run `scripts/guide-pictures.sh`. The numbers on the picture of the window are in `NUMBERS` in `src/shot.rs`.
