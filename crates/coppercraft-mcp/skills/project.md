# Project: revisions, merging, teams, releases, saving and undo

## Revisions and merging

**Keep revisions.** The first save makes the folder a git repository. `vcs.commit {"message": "what changed"}`
 saves the project and every open part or footprint with edits (`parts_saved`; one that cannot be saved stops the
 commit and is named) and records a revision of the project's folder only (`vcs.status {}` lists what would go in; the rest of a
 larger repository, and submodules, are left alone); `vcs.diff {}` lists what changed since then object by object ("R1 moved 2.0 mm", and in
 `details` what it was and is now);
 `vcs.log`, `vcs.tag {"name": "sent-to-fab"}` and `vcs.discard` (back to the last revision) do the rest.
 `vcs.open {"rev": "HEAD~1"}` opens an old revision as a new, unsaved project and leaves the files alone.
 Branches merge object by object: `coppercraft-cli merge-driver` is registered for .ccprj/.ccsch/.ccpcb/.cceco/.cclib, so
 edits to different objects merge cleanly and only the same object changed twice conflicts.
 Nets are matched by name, and sheets, boards, parts and copper added on both sides are all kept (one side's
 get new ids). Two different sheets added under one file name conflict: rename one file (`git mv`) and its path in
 the .ccprj, commit, merge again. The first save or `vcs.commit` sets this up in an existing repository as well, with a
 `.gitattributes` in the project's folder; commit that file so clones use it too. The driver command
 is only written when it is missing or the program it names is gone, so the app and the command line
 leave each other's setting alone; a save that writes it says so in `note`.
 In a library the parts both sides added are all kept with their symbols and footprints; a part changed on both sides conflicts.
 Opening the merged project links each board part to its schematic part again where ids clashed. If both branches
 gave a new part the same designator, a board part of that name is linked to neither: `design.check` names them;
 rename one, then update the PCB. Two different 3D models added under one id always conflict (`prefer` does not
 settle it): the message says which id to change.
 After a merge run `pcb.update_from_schematic`, `design.check` and `pcb.drc`: each side was only checked on its own.

## Teams and releases

 Sharing with a team (needs the `git` program; it uses your SSH agent or git credential helper and never
 prompts): `vcs.remote.set {"url": "git@server:team/board.git"}` once (no url shows it, "" removes it), then
 `vcs.commit` and `vcs.push {}`. If push says "pull first", run `vcs.pull {}` with everything committed (it refuses, naming them, while
 parts open from the repository have edits: `vcs.commit` saves them, `part.close` drops them): it merges
 object by object and reopens the project. When the same object changed on both sides nothing is changed and
 `conflicts` lists each one (`"component 21 (R1) was changed differently on both sides"`); settle them with
 `vcs.pull {"prefer": "ours"}` (keep yours) or `{"prefer": "theirs"}` (take the remote's), then push.
 An Untitled project takes its name from the file or folder it is first saved to.
 Releasing for the fab: `vcs.release {"name": "v1.0", "notes": "first order"}` once everything is committed and
 `design.check` is ready (otherwise it refuses and says what to fix). Open part and footprint edits are saved first and
 go in the release (`parts_saved`; one that cannot be saved stops it and is named). It runs the project's export set (its only
 .ccoutjob, `job`, or the default set) into `Project Outputs/v1.0/`, commits those files (later revisions keep
 them) and tags the revision `release/v1.0`. `vcs.releases {}` lists them with their folders. In the app:
 Project > Version Control > Release, or New release in the History panel.
 Every `pcb.update_from_schematic` and `sch.update_from_pcb` that changes something is kept as a change order:
 `project.change_orders {}` lists them newest first (date, who, direction, how many changes, `undone` when it was
 taken back) and `{"number": 4}` gives every change of Change Order 4. They are saved in `<project>.cceco` beside the
 project, one line each, so commit that file too (`vcs.commit` does). In the app: the Change orders chip in History.

## Saving copies, undo and missing files

 `project.save_as {"path": "copy/Copy.ccprj"}` saves the project to a new place with its own files only (sheets,
 boards, 3D models, .cclib libraries and their models, Export Set and rules files, sheet templates) and starts a fresh repository
 there; the session then works on the copy, and parts open from a library that came along save into its copy. Notes, datasheets, outputs and git history stay in the old folder:
 `left_behind` in the result names them (first 100; `left_behind_count` is the total), so copy what you need.
 `project.save_copy {"path": "snapshot/Snap.ccprj"}` writes the same copy but keeps the session on the original.
 Give every project its own folder: two in one folder would share sheet and board files, so `project.save`,
 `save_as` and `save_copy` refuse a new place beside another project and name a folder that works.
 Saving to a lone `.ccsch` or `.ccpcb` is refused when the project has more than that one document or any
 project-only data (parameters, variants, harness types, net names, a font, libraries, a logo, images, change orders):
 save it as a `.ccprj` instead.
 All three also refuse an existing file the session was not opened from, unless `overwrite: true`
 (that replaces the project there, sheets and boards included; `--overwrite` on the command line).
 When another session, program or git changed the open project's files, saving is refused too. `overwrite: true` then
 replaces what both changed (`replaced` in the result; the `.ccprj` is in it when its parameters, variants or libraries changed there) and keeps sheets and boards added there (`kept`): run `project.open` again to see those.
 `project.add_existing_to_project {"path": "../other/Power.ccsch"}` copies the sheets and boards of another .ccsch, .ccpcb or .ccprj into this project; ids and names already in use are renumbered or renamed (Power becomes Power 2), and the result lists the new sheet and board indices.
 The other project's variants, project parameters, logo, libraries and sheet templates do not come along: `warnings` in the result names each one left out and the command that sets it here.
 Undo is per step: `edit.history {}` lists the undo and redo titles, and `edit.undo {"steps": 3}` or
 `edit.redo {"steps": 1}` move several at once (results list the titles undone or redone).
 `project.open` opens a design whose 3D model files are gone (`models/<hash>.step`): `warnings` names each one, its parts get a plain body,
 and saving keeps the model listed until its file is back.
 The same goes for a missing `logo.png` or sheet picture (`images/<hash>.png`): it is not drawn until its file is back.
 A `project.save` that fails (a locked file, a full disk) saves nothing and leaves the files as they were: do what the error says, then save again.
 `missing` in its result names listed sheet and board files that were not there. While a sheet is missing, `design.check` blocks (`sheets_opened`)
 and both updates between schematic and board are refused: put the file back and open the project again.

## Recover after a crash

**Recover after a crash.** The app autosaves to `.coppercraft/autosave/` (ignored by git). When `project.open`
 returns a `recovery` entry, `project.recover {}` restores the unsaved work, or `project.recover {"discard": true}`
 throws it away. Until you do one of these, `project.save` keeps it and its result has `recovery` too; what you do meanwhile is autosaved beside it. Work in another window that is still open is not offered: it has its own autosave. After `project.save_as` it is still the old project's, so run the command in `next`, which gives its `path`. When recovering returns a `recovery` entry again, another one still waits. An entry with `older_than_files` lacks what another window or git saved to the files meanwhile: recovering it replaces that work in the open project. `newer`, there and in the result of recovering, names the files saved meanwhile. The save after recovering is then refused and names the files, and `overwrite: true` replaces them, so ask the user first or commit the files. After an autosave that an older version wrote, which does not say what the files held, that save is refused once in any case, and says so. Sheets and boards that somebody else added stay beside yours (`kept`). Symbols and footprints that were open with unsaved edits come back too: `parts` lists them, and
 `part.save` keeps each.
