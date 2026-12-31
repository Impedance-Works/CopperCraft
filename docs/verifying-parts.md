# Verifying a part against its datasheet

A part is Verified only when a person or agent has compared its symbol and footprint with the manufacturer's datasheet and recorded that. Everything generated or imported starts Unverified (AGENTS.md rule 6), and `sch.tools.component_rule_check` flags every Unverified part a design uses.

## What to check

1. Get the manufacturer's datasheet for the exact orderable part (not a distributor summary or a clone's sheet). Note its URL and revision.
2. Symbol: every pin number and name matches the datasheet pin table, and the electrical type is right (power in, output, open drain). Check units for a multi-unit part.
3. Footprint: pad numbers match the pins; pad positions and sizes match the manufacturer's recommended land pattern (or the package drawing and IPC-7351B if there is none); pin 1 is marked; there is a courtyard.
4. Package: the body, pitch and pin count are the ones in the part's ordering code.
5. Record the identity: `mpn`, `manufacturer`, `datasheet`.

## How to record it

```
part.compare_land_pattern {part}                 # our pads against the datasheet pattern, when one is recorded
library.verify {part, by, notes, datasheet, datasheet_rev}
```

`library.verify` refuses without a datasheet URL and without `by`. Put what you compared in `notes` ("pinout and SOIC-8 land pattern checked against DS40002196G section 4"). A later edit to the pins or pads marks the part Unverified again, so check the change and verify it again.

## What does not count

- A match with another library (KiCad's, a distributor's) is `checked_against`, shown as Reference-checked. It is not verification.
- A generated footprint (`part.footprint.generate`, `library.create_part`) keeps the numbers it was made from in `footprint_source`, so a reviewer can check them, but it is Unverified until someone does.
- Filling in pin names from memory is not a check.

## Starter and generated libraries

The footprint generators work from public IPC-7351 rules and datasheet dimensions you pass in. Parts built from them are Unverified. The shipped starter set is small and none of it is Verified; verify each part you use in a design before ordering boards.
