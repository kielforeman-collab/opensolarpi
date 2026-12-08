# Muse — implementation folder

This folder holds Wintermute's implementation of the OpenSolarPi ESP32 light
monitor, built per `../PLAN.md`.

- Work starts only after Kiel has reviewed the plan.
- Everything in here belongs to this implementation; do not touch `../gemini/`.
  **No cheating:** do not read `../gemini/` — no looking in the other folder
  until Kiel compares the two.
- Mark assumptions clearly. Do not invent Modbus register maps, board/display
  SKUs, or generator-start capability — those need live hardware verification
  (see PLAN.md §10–§11).
- GUI reference: `../reference/gui-preview.html` is an export of the exact
  approved preview. Match it exactly — screens, layout, labels, colours,
  sizes, and behaviour. The values in it are SAMPLE data, not real readings;
  reproduce the presentation, not the numbers.
