# Velora Store

The apps of the Microsoft Store, without its own window, which only works with Explorer.

`velora-store.exe [updates | <product id> | <words to look for>]`

| File | What it does |
| --- | --- |
| `window.rs` | The window: navigation, what is asked for and when, keyboard and mouse |
| `pages.rs` | What each page shows |
| `service.rs` | Runs the command of the store and reads what it says |
| `pictures.rs` | Brings logos and screenshots |
| `owned.rs` | How Windows knows what is installed, to open it and show its icon |
| `words.rs` | Categories, and how problems are told |

## Where everything comes from

The Microsoft Store of Windows includes a command, `store.exe`, that works with any desktop and answers in lines of JSON. Velora Store is a window on it: it keeps no list of its own, and what it installs is installed by Microsoft's service, with the account of the user.

| What | Command |
| --- | --- |
| Rankings | `store browse-apps`, `store browse-games` |
| Search and product pages | `store search`, `store show`, `store similar` |
| What is on the computer | `store installed`, `store updates` |
| Changes | `store install`, `store update --apply` |

Pictures only come from the servers where the store keeps them. If Windows has no such command, the page says so and offers the web of the store.

Before version 22611 the command did not know JSON. Velora Store then offers to update the Microsoft Store through `store update`. That command waits for the update and the update waits for it to close, so it is closed once it has nothing more to say.

Closing the window while something is being installed hides it, and it goes away when that ends.
