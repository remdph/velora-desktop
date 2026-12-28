# Velora Intelligence

Runs command-line AI agents without a window and turns their replies into a conversation. It is a separate process so that agents keep working when you close Search, switch to Explorer or update the rest. It closes by itself when there is nothing left to do.

| File | What it does |
| --- | --- |
| `dialect.rs` | How each agent is spoken to and how its reply is read |
| `run.rs` | The agent process, which is closed along with everything it opened |
| `host.rs` | The task list and the commands from other components |

The conversation is shown in Velora Search (`velora-search/src/talk.rs`). Which agents are looked for, in what order, and the conversation format are in `velora-core/src/agents.rs`.

The task list and the conversations are saved in `agents`, inside the data folder.
