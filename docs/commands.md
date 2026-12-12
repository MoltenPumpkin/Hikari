# Commands

Hikari understands requests by matching them against **command files**. The
built-in ones live in [`commands/`](../commands) in this repository; your own
go in `~/.config/hikari/commands/*.toml` and load (and reload) by themselves.
`hikari commands` lists everything Hikari knows, and `hikari commands timer`
filters the list.

## Saying things

Start every request with **"Hikari"**. One sentence can hold several
requests, joined by "and", "then", "and then", "also" or a pause:

> Hikari, set a timer for 10 minutes and turn the volume down to 30 percent.

Commands that change something you cannot easily undo (shutting down,
restarting, logging out, sleeping, locking) **always ask first**, whoever asked
for them. For about 6 seconds after a question you can answer without the wake
word:

| Answer | What happens |
|---|---|
| "yes", "yeah", "sure", "go ahead", "do it" | Runs it, then anything else you asked for in the same sentence |
| "no", "nope", "not now" | Leaves it undone, carries on with the rest |
| "skip" | The same as no |
| "cancel", "never mind" | Drops it and everything after it |
| anything else | Treated as a new request |

If Hikari is only fairly sure what you meant, it checks: "Did you mean: set a
timer for 10 minutes?" If it has no idea, it says so plainly. Hikari's own
answers are never prefixed; answers from Claude (phase 7) always begin
"Claude says…".

From a terminal, `hikari say …` does the same as speaking (answer questions
with `hikari say yes`), and `-q` keeps it from speaking aloud.

## Writing your own

A file holds any number of `[[command]]` tables:

```toml
# ~/.config/hikari/commands/home.toml

[[command]]
id = "home.backup"
summary = "Back up my documents"
phrases = ["back up my (files|documents)", "start [the] backup"]
examples = ["back up my documents", "start the backup"]
run = ["rsync", "-a", "/home/me/Documents/", "/mnt/backup/Documents/"]
say = "Backup started."
confirm = true

[[command]]
id = "home.search"
summary = "Search the web"
phrases = ["search [the web] for {query}", "look up {query}"]
examples = ["search for rust iterators", "look up the weather in Denver"]
run = ["xdg-open", "https://duckduckgo.com/?q={query}"]
say = "Searching for {query}."
```

| Key | Meaning |
|---|---|
| `id` | Unique name, `category.name`. Reusing a built-in id replaces that command. |
| `summary` | One line for `hikari commands` and "what can you do". |
| `phrases` | The ways to say it (syntax below). |
| `examples` | Sentences that must reach this command; the test suite checks every one. |
| `run` | A program and its arguments, started in the background. It is run directly, not through a shell, so a spoken slot can never inject shell commands. |
| `say` | What Hikari replies (default "Done."). |
| `confirm` | Ask "Do you want me to …?" before running. |
| `category` | Grouping; defaults to the file name. |

### Phrase syntax

| Syntax | Meaning | Example |
|---|---|---|
| `word` | A word (small mispronunciations are forgiven) | `open` |
| `(a\|b)` | One of several | `(open\|launch\|start)` |
| `[word]` | Optional | `turn [the] volume up` |
| `{slot}` | A value, named after its kind | `set a timer for {duration}` |
| `{name:kind}` | A value with its own name | `convert {amount:number} {from:unit} to {to:unit}` |

Slot kinds, and what they accept:

| Kind (and other names for it) | Accepts |
|---|---|
| `duration` | "ten minutes", "an hour and a half", "90 seconds", "a couple of minutes" |
| `time` | "7 am", "half past six", "quarter to nine tonight", "noon", "19:30" |
| `number` (`count`) | "three", "forty two", "2.5" |
| `percent` (`level`) | "30 percent", "half", "max" |
| `text` (`label`, `query`, `message`, `words`) | Free text |
| `unit` | "miles", "degrees celsius", "cups" |
| `place` (`city`, `timezone`) | "Tokyo", "Germany", "Pacific time" |
| `expr` (`expression`, `math`) | Spoken arithmetic: "12 times 7 plus 3" |
| `app`, `theme` | An installed application or a theme, matched by name |

In `run` and `say`, `{slot}` is replaced with the words that filled it.

## How matching works

Hikari normalises what it heard (numbers spoken as words become digits,
contractions expand, "a.m." becomes "am"), strips the wake word, and scores
every phrase. Exact words cost nothing; near-misses, skipped optional words
and extra words cost a little. The score becomes a confidence:

| Confidence | Hikari… |
|---|---|
| High (0.8 and up, and clearly ahead of the runner-up) | runs it, or asks first if it is marked `confirm` |
| Medium (0.55 to 0.8) | asks "Did you mean …?" |
| Low | says it is not sure (phase 7 hands these to Claude, if you add a key) |

A sentence is split into several commands only when every part matches well
and the split beats reading it as one request, so "remind me to buy milk and
eggs" stays one reminder.

## Checks

`cargo test -p hikari-commands` routes every example of every command and
fails if any reaches the wrong command or is less than highly confident, and
checks multi-command sentences, joining words inside a command, and requests
that must not match. CI runs it on every push.
