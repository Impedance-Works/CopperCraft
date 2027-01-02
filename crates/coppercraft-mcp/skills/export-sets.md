# Export sets: outjob templates and outputs, JLCPCB and PCBWay files

 For any other fab, `template.outjob.custom {"name": "My fab"}` writes a job with generic BOM and pick and place
 columns (`My fab.ccoutjob`, numbered if taken); change its outputs with the `outjob.output` commands.
 Turn one of its outputs off (or back on) with `outjob.output.enable {"job": "JLCPCB.ccoutjob", "output": "Assembly/Assembly Drawing", "enabled": false}`;
 a disabled output is skipped by outjob.run.
 The templates start with a Validation container (design rules, electrical rules, design check) and set
 `stop_on_validation_errors`: enabled checks run before generating other outputs, including when `only` selects a fabrication output or container. When a check fails, outjob.run writes the validation reports and names the failure.
 Run a single container with `"only": "Fabrication"` to make only its files; the checks still run. An `only` that names no container or output is refused, naming the ones there.
 Change an output's settings with `outjob.output.set {"job": "JLCPCB.ccoutjob", "output": "Assembly/Pick and Place", "settings": {"units": "mil"}}`
 (only the values to change; a wrong name is refused with the names that output has).
 `pcb.component_links {"board": 0}` lists how each board part is tied to a schematic part (linked, board only, schematic only); `pcb.component_link.set {"component": "R7", "schematic": "R2"}` ties a board part to a schematic part by unique id (omit `schematic` to unlink). Several board parts can be tied to one schematic part, as the connectors a compute module on the sheet plugs into: each gets its own BOM and pick-and-place row with its own designator, parameters, position and rotation, and the schematic part's DNP stays with its own line.
 `outjob.setup {"kind": "gerber"}` (or `nc_drill`) finds the project's Gerber or NC Drill output, writing the project's default Export Set and adding the output when missing (so it writes files), and returns its `job`, `output` and current `settings` (the Gerber Setup and NC Drill Setup dialogs edit exactly these).
 Add an output with `outjob.output.add {"job": "JLCPCB.ccoutjob", "kind": "design_check"}` (kinds: gerber, nc_drill, gerber_job, fab_notes,
 fab_drawing_pdf, ipc2581, pick_and_place, assembly_pdf, schematic_pdf, step, bom, netlist, drc_report, erc_report, design_check; it joins the
 container of its group (or one named after it), or a new one). drc_report, erc_report and design_check write HTML check reports when the job runs.
 `outjob.output.delete`, `outjob.output.rename {"name": ...}` and `outjob.output.move {"by": -1}` edit the list; `outjob.undo {"job": ...}`
 and `outjob.redo` step through the edits of one job file.
 Each output writes into one container (a folder, or one zip): `outjob.output.link {"job": ..., "output": "Assembly/Assembly Drawing", "container": "Docs"}`
 moves it to another; `outjob.container.add {"job": ..., "kind": "zip", "name": "Docs"}`, `outjob.container.set {"container": ..., "name"|"folder"|"zip": ...}`
 and `outjob.container.delete` (empty containers only) edit the containers. A board output can be made from another board of the
 project with `outjob.output.source {"job": ..., "output": "Fabrication/Gerber", "source": "Panel"}` (null: the board the job runs for).
 JLCPCB's BOM is Comment, Designator, Footprint, LCSC Part # and its CPL Designator, Mid X, Mid Y, Layer, Rotation;
 PCBWay's BOM carries Mfg Part # from `MPN`. A column written `Header=Source` (`LCSC Part #=LCSC`) takes its header
 and its values from different names. Put a part's LCSC number in an `LCSC` parameter (`sch.set_param`);
 without one the BOM warns and the assembler matches by value and footprint (`design.check` also warns `mpn`, non-blocking); starter parts whose MPN maps to a
 confirmed JLCPCB number get the `LCSC` parameter when placed, and `design.check` lists the rest (check `lcsc`,
 non-blocking, on a board with JLCPCB rules; check `value`, also non-blocking, lists parts with no Value). Look numbers up at jlcpcb.com/parts by MPN. The JLCPCB job's CPL
 has `"jlcpcb": true`: Mid X/Y are the middle of each part's pads, rotations carry per-package offsets for
 SOT-23, SOIC/TSSOP, QFN, QFP, USB-C, JST and the like (rules in `crates/coppercraft-outjob/src/jlc.rs`, sourced from the
 JLCKicadTools community table because JLCPCB publishes none) and bottom parts are written `offset - rotation + 180`. The generic PnP prints each part's rotation as stored.
 Check orientations in JLCPCB's placement preview before paying. The `.ccoutjob` is plain JSON: edit
 its columns and file names to suit another assembler. The JLCPCB and PCBWay Gerbers carry the outline and V-score
 only (`"mechanical": [9]`), so courtyards and assembly layers never reach the fab.
 Before ordering, read the zip back: `reports.fab_files {"path": "Project Outputs/<zip>"}` lists each file's
 function, side, object count and extent from the files themselves, and warns when the top copper, the outline or
 the drill file is missing. In the app, File > Open of the zip shows the same files layer by layer (Gerber preview).
 outjob.run's `warnings` name the BOM lines an assembler will query: `no LCSC part for C2, C3` (set the LCSC
 parameter only to a number checked on jlcpcb.com/parts for that MPN, never from memory) and `no Comment for J1`
 (no Value parameter, so nothing to check the part against).
