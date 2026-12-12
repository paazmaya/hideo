---
title: "Charts"
hero: "images/hero.png"
---

# Charts

A flowchart:

```mermaid "A flowchart"
graph TD
  A[Start] --> B{Choice}
  B -->|yes| C[Do it]
  B -->|no| D[Skip]
  C --> E[End]
  D --> E
```

A sequence diagram:

```mermaid "A sequence diagram"
sequenceDiagram
  participant A as Alice
  participant B as Bob
  A->>B: Hello
  B-->>A: Hi back
```

A class diagram:

```mermaid "A class diagram"
classDiagram
  class Animal {
    +String name
    +speak()
  }
  Animal <|-- Dog
```

A state diagram:

```mermaid "A state diagram"
stateDiagram-v2
  [*] --> Idle
  Idle --> Running: start
  Running --> [*]: stop
```

An entity-relationship diagram:

```mermaid "An entity-relationship diagram"
erDiagram
  CUSTOMER ||--o{ ORDER : places
  ORDER ||--|{ ITEM : contains
```

A pie chart:

```mermaid "A pie chart"
pie title Pets
  "Dogs" : 386
  "Cats" : 85
  "Rats" : 15
```

A Gantt chart:

```mermaid "A Gantt chart"
gantt
  title Plan
  dateFormat YYYY-MM-DD
  section A
  Task one :a1, 2026-01-01, 10d
  Task two :after a1, 5d
```

A mind map:

```mermaid "A mind map"
mindmap
  root((Book))
    Chapters
      One
      Two
    Appendix
```
