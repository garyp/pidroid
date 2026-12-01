# Upstream issue drafts (owner may file; not filed)

From the UX batch Task 2 investigation, 2026-12-01.

**Flutter: YearPicker initial scroll ignores text scale.**
`YearPicker` scrolls to the initial year using a fixed row height (`_itemExtent`), but with `textScaler` > 1 the rows are taller, so the list opens far from the selected year (with a 1080x2400 @2.625 view, scale 1.3, firstDate year 1, it opened around 1906 instead of 2026). Expected: initial offset computed from the scaled row extent. Repro: `showDatePicker(firstDate: DateTime(1), lastDate: DateTime(9999))` under `MediaQuery(textScaler: TextScaler.linear(1.3))`, tap the year dropdown.

**a2ui_flutter: DateTimeInput spans year 1 to 9999 without min/max.**
`buildDateTimeInput` falls back to `DateTime(1)` and `DateTime(9999, 12, 31)` for the DatePickerDialog range, which makes a ~10000-year list (and exposes the Flutter scroll bug above). Suggest a bounded default (e.g. today +/- 100 years) or documenting that agents should give `min`/`max`.

