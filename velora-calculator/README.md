# Velora Calculator

What the calculator of Windows does, without Explorer.

`velora-calculator.exe [standard | scientific | graph | programmer | dates | money | <kind of unit>]`

| File | What it does |
| --- | --- |
| `calculator.rs` | The window: pages, menu, keyboard and mouse |
| `engine.rs` | What each key does. It knows nothing about how it looks |
| `keys.rs` | Which keys each mode has, and where |
| `number.rs` | Numbers of 256 bits, and how they are written in each country |
| `graph.rs` | Graphs of functions |
| `units.rs` | Units |
| `money.rs` | Currencies |

`0.1 + 0.2` is `0.3`: numbers have more than 70 digits, and are only rounded to be shown.

Exchange rates come from [exchange-api](https://github.com/fawazahmed0/exchange-api), a public list (CC0) that changes once a day. They are asked for when the page of currencies is opened, and kept for when there is no connection. The date of the rates is always shown.
