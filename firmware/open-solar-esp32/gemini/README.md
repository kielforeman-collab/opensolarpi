# Gemini — implementation folder (brief)

Implement the OpenSolarPi ESP32 light monitor in THIS folder only, following
`../PLAN.md` in the parent directory. That plan is the shared brief: same
hardware, same toolchain decision, same layout rules, same constraints.

Rules:
- Work only inside this folder. Do not touch `../muse/` or any other part of
  the repo. **No cheating:** do not read `../muse/` — no looking in the
  other folder until Kiel compares the two.
- Target stack (per the plan): ESP-IDF v5.5.x + std Rust + Slint. Tight,
  low-memory code; the plan's memory budget in §5 is the target.
- The UI must match the preview Kiel approved (`light-monitor-gui-preview`
  artifact): six screens, 1280×800 landscape, 640×480 essentials-only
  fallback, no scrolling anywhere.
- GUI reference: `../reference/gui-preview.html` is an export of the exact
  approved preview. Match it exactly — screens, layout, labels, colours,
  sizes, and behaviour. The values in it are SAMPLE data, not real readings;
  reproduce the presentation, not the numbers.
- Generator Start/Stop stays LOCKED until a live Modbus scan verifies the
  link and the register mapping is known. Do not fake-enable it.
- Mark every assumption clearly. Do not invent Modbus register maps,
  board/display SKUs, or generator-start capability — those need live
  hardware verification. Leave TODOs where the plan flags an open question
  (PLAN.md §10–§11).
- Nothing here is pushed or merged without Kiel saying so.
