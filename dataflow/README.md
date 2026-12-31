# Data library

Everything that Chevron sends out of a computer goes through this library. It decides what may leave, takes private parts out of texts, and writes down what left. It has no window and doesn't use the network, so it can be reviewed and tested by itself.

## Who may get what

| | AI agents | Team folder | Posit Connect | GitHub | Services with plans | Other computers (SSH) |
|---|---|---|---|---|---|---|
| Code and text | Yes, after cleaning | Yes | Yes | Yes | Only changes to tasks that you ticked | Yes |
| Notebooks | Only what was typed, after cleaning | Like code without results, like data with them | The same | The same | **Never** | Like the team folder |
| Data and results | **Never** | Only files you chose | Only files you chose | Only files you chose | **Never** | Only files you chose |
| Passwords and keys | **Never** | **Never** | **Never** | **Never** | **Never** | **Never** |

Services with plans are Azure DevOps, TeamDynamix and Wrike. They get no files at all. If cleaning finds something in a change, the change is refused instead of being sent with a hole in it.

What a file is depends on its name. Any kind of file that the library doesn't know counts as data. Pictures count as results, except those in `docs/images`. They belong to the user guide, and somebody looked at each one before it went there.

The last column is for uploads to a folder on a server. Downloads from there have a rule of their own, `downloads`: code and text may come, data only if you chose it, and files with passwords or keys stay on the server.

What you save, commit or decide in a project on a server stays in that project, so it isn't a transfer. What an agent gets from there is, and follows the first column.

## What cleaning takes out

- Passwords, API keys, private keys and passwords in web addresses.
- Social Security, medical record, Medicare and Medi-Cal numbers, and member, patient and policy numbers that follow such a word. Lists count too: `mrn %in% c(…)`.
- Dates of birth, phone numbers and email addresses.

- Every key that the program itself keeps, by its exact value. `Known` finds it as it is, and also as it is written in a web address, in JSON or in base64. For a key with several lines, one line is enough. Keys with fewer than six characters are not looked for.

Each of these becomes `[left out]`.

**It can't recognise names, addresses or other dates.** They have no fixed pattern. `Finder` is the place for something that can find names, such as a language model on the same computer. Nothing like that is included yet.

Files that go to the team folder, a server or GitHub are copied as they are, because changing them would break the code. The window shows a warning before they go. A file with a key that the program keeps is refused, even after a yes. For a key with fewer than 12 characters there is only the warning.

## Rules for an organisation

Put them under `flow` in `defaults.json`, next to the program:

```json
{ "flow": { "agents": "never", "connect": { "data": "never" } } }
```

- Places: `agents`, `team`, `connect`, `github`, `plans`, `ssh`, and `downloads` for files that come from a server to this computer.
- Rules: `never`, `ask` (not for agents) and `yes`, for everything or for `code` and `data` separately. For `plans`, `ask` and `yes` are the same, because nothing goes there without your click.
- Rules can only make the table above stricter. `"agents": "yes"` doesn't give data to agents.
- If the file has a mistake, nothing leaves or comes until it is corrected.

## The record

Each thing that left, or was refused, is one line in a file for the month. It holds the time, the place, the project, the names of the files, their size, and what kinds of things were taken out. It never holds the contents. On Windows the files are in `%APPDATA%\Chevron\What Left`, on Linux in `~/.config/chevron/What Left`. If a line can't be written, nothing is sent.

A `Witness` hears about each of these lines, too. That is how they get into Chevron's audit log, if somebody has turned it on.

## How the code enforces it

Code that sends something only accepts a `Cleared` value. Only this library can make one, it is good for one destination, and taking the content out writes the line in the record.

```rust
let agent = To::new(Kind::Agent, "Claude Code");
let page = flow.page(&agent, "Flu Watch", root, "scripts/load.R")?;
send(page.deliver(&agent)?);
```

Someone who only saw the cleaned text can still propose a change to it. `Flow::veil` puts the change into the whole text, and what was left out stays where it was. A line with `[left out]` in it can stay as it is or go, but it can't be changed or copied.

## What it doesn't cover

- The agents' own tools. Claude Code, Codex and Copilot can read files and run commands without Chevron, unless you start them without those tools.
- Scripts you run in R or Python. They can send anything that you can.
- Work saved directly in a shared project, and data that scripts write there.
- Files over 5 MB are not searched for kept keys.
- The names and titles you give an app on Posit Connect, and the messages of your commits.
- Other programs on the computer. Git is covered when Chevron pushes, but not when you use it in a terminal.
