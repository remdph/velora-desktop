# Languages

Velora follows the display language of Windows, and *Settings → System → Language of Velora* changes it for every application at once. It speaks English, Spanish, French, Italian, German, Portuguese (Brazil), Japanese, Chinese (simplified and traditional), Korean and Russian. In any other language it is in English.

## Where the texts are

English and Spanish are in the sources, side by side: `tr("Save", "Guardar")`. The others are in [`velora-core/languages`](../velora-core/languages), one file for each language, with a line for each text and a tab between its three parts:

```
Save	Guardar	Speichern
```

The Spanish is there because some English words mean several things. These files are installed next to the programs, and each program only reads that of the language in use.

## To correct a translation

Change the third part of its line. `{}` stands for a value: there have to be as many as in English, and `{1}`, `{2}` put them in another order. `\n` is a line break. In Russian, what goes after a number has two forms with a bar between, for 2 to 4 and for 5 or more: `дня|дней`.

The translations into languages other than English and Spanish were made by an artificial intelligence and have not been read by native speakers yet. Corrections are very welcome.

## To add a text

Write it with `tr`, and add its line to every file: `cargo test -p velora-core i18n` says what is missing. For a sentence with something inside, use `fill(tr("Close {}", "Cerrar {}"), &[name])` instead of joining pieces, because each language puts it somewhere else. For amounts there are `plural` and `counted`.

In debug builds, whatever is still said in English is written in `%LOCALAPPDATA%\Velora Dev\untranslated.txt`.

## To add a language

1. Add it to `LANGUAGES` in [`i18n.rs`](../velora-core/src/i18n.rs), and to the choices of `system.language` in [`schema.rs`](../velora-core/src/theme/schema.rs).
2. Copy one of the files as `velora-<code>-language.txt` and translate its third part.
