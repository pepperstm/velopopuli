# Comments in the code

The code should explain itself to someone who arrives cold, whether a person or an agent: not only *what* a piece does, but *why it is that way*, so they can tell what is safe to change. These pages give the big picture. Comments give the reasons, right where someone is about to change the code.

## What gets a comment

- **Every file** opens with a module comment (`//!` in Rust, a `/** … */` block in TypeScript). It says what the file is for, where it sits in the flow (who calls it, what it hands on), and the one or two decisions that shape it.
- **Every number that isn't obvious**, and every value that had to be found by trial: time limits, thresholds, scales, clamps, retry counts, cache formats.
- **Every workaround** for a device, platform, browser or service. Name the device, platform or service, and link the issue or PR where it was found.
- **Every road not taken** that someone would otherwise take again: "not X, because Y".
- **Every invariant that holds across files**: an order things must happen in, or two values that must change together.

What doesn't get a comment: code that says what it does already. Don't narrate (`// loop over the devices`). Don't repeat the type signature.

## Say where the reason comes from

A reason is only useful if the reader can tell how far to trust it. Every reason should be one of these:

| Kind | What it means | How to write it |
|---|---|---|
| **Spec** | Fixed by a standard or a documented protocol. Don't change it. | Name the spec and the section or field: `FTMS Indoor Bike Simulation Parameters: the grade field is in 0.01 % steps.` |
| **Observed** | Found on a real device, platform or service. Change it only with a new test on the same kind of hardware. | Say what was seen and link it: `A KICKR SNAP rejects the second of two quick writes (#146).` |
| **Judgement call** | Chosen without measuring. Safe to tune. | Say what it trades off: `Judgement call: long enough to ride out a dropped packet or two, short enough that a sensor that's gone stops counting within a few seconds.` |

Never invent a reason. If the history (commit messages, issues, PR reviews, [HANDOFF.md](../../HANDOFF.md)) doesn't say why something is the way it is, and the code and specs don't show it either, call it a judgement call and say what it seems to trade off. It's better to admit that than to make up a story the next person will trust.

## Keeping them true

- A change that makes a comment wrong fixes the comment in the same PR. Reviewers check for this.
- Link issues and PRs by number (`#146`). They outlive anyone's memory of the conversation.
- Long reasoning that spans several files belongs in these developer pages. The comment then points there in a line.

## Checking a comments-only change

PRs that only add or reword comments can be checked mechanically:

```bash
python3 scripts/comments_only.py . origin/main HEAD
```

It strips comments from every changed `.rs`, `.ts`, `.tsx` and `.wgsl` file at both versions and compares what's left, ignoring whitespace. It fails if any code changed, and it lists any other files for a check by eye.
