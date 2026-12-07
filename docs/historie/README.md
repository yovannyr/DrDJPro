# Projekthistorie

Die folgenden Dokumente beschreiben den Stand zum Zeitpunkt ihrer Erstellung. Für die Bedienung der heutigen Anwendung siehe das [Praxis-Handbuch](../handbuch/README.md).

## Oberfläche und Architektur

- Der [Slint-Prototyp](ui/UI_SPIKE.md), der [Migrationsbericht](ui/ui-migration.md) und der [Entwurf der Modern-Ansicht](ui/ui-alternative-layout.md) dokumentieren drei Schritte der UI-Entwicklung.
- Die [Bestandsaufnahme der .NET-Anwendung](architektur/ARCHITECTURE_BASELINE.md) beschreibt den Ausgangspunkt der Migration. Der [frühe Rust-Architekturentwurf](architektur/RUST_ARCHITECTURE.md) hält die damals erwogene Zielstruktur fest.
- Die [nummerierte Softwareübersicht mit Abbildungen](https://github.com/yovannyr/DrDJPro/blob/7346029af14b37349785303d23ade055b7a7cbe3/docs/Software%C3%BCbersicht.md) und das [Referenzhandbuch](https://github.com/yovannyr/DrDJPro/blob/7346029af14b37349785303d23ade055b7a7cbe3/docs/DRDJ-UserManual-DRDJ.pdf) sind im Git-Stand vor der Bereinigung einsehbar. Sie dienten zum Vergleich von Layout und Bedienverhalten.

## Prüfungen und Statusberichte

| Nachweis | Was sich damit nachvollziehen lässt |
|---|---|
| [Lokale Validierung](pruefungen/LOCAL_VALIDATION.md) | Build-, Laufzeit- und Gerätetests an den jeweils angegebenen Entwicklungsständen. |
| [Code-Review vom 25. Oktober 2026](pruefungen/2026-10-25-claude-opus-review.md) und [zugehörige Metadaten](pruefungen/2026-10-25-claude-opus-review-metadata.json) | Befunde und Prüfbedingungen des damaligen Reviews. |
| [Implementierungsstand vom 9. November 2026](pruefungen/IMPLEMENTATION_STATUS_FINAL.md) | Zwischenstand der P-b-Slices einschließlich der damals blockierten Anbieteranbindung. |
| [Windows-UI-Prüfung vom 21. und 22. November 2026](pruefungen/UI-PRUEFBERICHT-2026-11-21.md) | Nachprüfung des Ladens per Drag-and-drop und Hörprobe an beiden Decks mit dem MC4000. Weitere Geräteprüfungen stehen im [Hardware-Testplan](../MC4000_HARDWARE_TEST_PLAN.md). |
