# Velora Keyboard

Shortcuts, keyboards and languages. It listens to keys in its own process, `velora-keys.exe`, which Velora Desktop starts. Velora Settings uses the library to show the connected keyboards.

The engine (`engine.rs`) and the router (`router.rs`) come from MagicKey and keep their comments and tests.

There are two independent choices:

- **Your own keys** (`shortcuts.mac_…`): what each shortcut of macOS does is in `mac.rs`, and its keys in the configuration.
- **Shortcuts** (`keyboard.shortcuts`): the Windows ones, the macOS ones, or those of each keyboard's system.
- **Each keyboard** (`keyboard.devices`, by vendor and model): what type it is, what the keys next to the space bar do and which layout is used when typing on it.

| File | What it does |
| --- | --- |
| `devices.rs` | Detects keyboards and combines the two choices into a profile |
| `layer.rs` | Listens to the keyboard, with high priority |
| `remote.rs` | The layer as seen from the desktop: starts it and receives what it asks for |
| `everywhere.rs` | The layer with permission for administrator windows: install, remove and start it |
| `router.rs` | Which keyboard each key comes from |
| `engine.rs` | What Windows should receive, and what is printed on Apple keyboards |
| `windows_of.rs` | Close, minimize and hide windows |
| `languages.rs` | Installed languages: switch, add and remove them |
| `brightness.rs` | Monitor brightness over DDC/CI |
| `magickey.rs` | Coexistence with MagicKey: the two never run at the same time |

The keyboard hook is only installed if a connected keyboard needs it. It is a separate process because a hook does not receive the keys of its own program's windows if that program also uses Raw Input: inside the desktop process, shortcuts failed on the desktop itself.

## Administrator programs

Windows does not let a normal program read or send keys in them. With the user's permission, asked only once, a copy is installed in `Program Files\Velora` along with a scheduled task that starts it. That copy gives up being an administrator before listening to anything: it keeps the high integrity level, which is what Windows checks for keys, and no other privilege. No one else can change it, because the folder belongs to administrators.

It is turned on and removed in Settings > Keyboard, and the uninstaller also removes it.

Without that permission, those windows are handled by a helper, which Terminal, Files and Monitor start when they run as administrator (`serve_administrator` in `layer.rs`). It is another process of the same executable, runs only while whoever started it is open, and steps aside as soon as a normal window comes to the front.
