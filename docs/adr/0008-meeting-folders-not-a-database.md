# Each meeting is a folder of JSON and audio files, with no database

The library stores one folder per meeting, named by its creation time in Unix milliseconds, holding `meta.json`, the transcript, the notes and the audio files. There is no SQLite or other database. We decided this on 2026-09-27 for the first desktop app, and the roadmap allows SQLite only if search across meetings needs it.

Two rules depend on the layout. Deleting a meeting removes its folder and everything derived from it, which UU PDP's deletion rule requires. Every JSON write goes to a temporary file in the same folder and is renamed over the target, so a crash never leaves half-written JSON.
