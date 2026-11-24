# Each meeting is a folder of JSON and audio files, with no database

The library stores one folder per meeting holding its metadata, transcript, notes and audio files. There is no SQLite or other database. We decided this on 2026-09-27 for the first desktop app. Deleting a meeting deletes its folder, which covers derived data as UU PDP requires, and a crash leaves files that recovery can read. Reopen this if search across meetings needs an index.
