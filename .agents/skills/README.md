# Agent skills для репозитория Mundus

Проектный слой скиллов в `.agents/skills/`. Его подхватывает Vibe и другие
ACP-совместимые харнессы как project scope, наряду с `~/.agents/skills/`.

Принцип набора: тонкий проектный слой поверх плагина pstack. Общие workflow
(architect, swarm, interrogate, tdd, code-review и остальные) делегируются скиллам
`pstack:<name>`, которые уже установлены глобально. Здесь лежит только то, что
знаем мы об этом репозитории и что нельзя вывести из общих скиллов.

## Карта

| Скилл | Когда загружать |
| --- | --- |
| `mundus-gates` | Прогон проверок, выбор гейта, правила хуков hk |
| `mundus-rust-conventions` | Написание и ревью Rust: линты, размеры файлов, операции, Mundus Core, пины |
| `mundus-ui` | Правки `manager/ui`: бандл, hot reload, демо, запрет трогать рабочий стол |
| `mundus-verification` | Доказательство поведения Engine/Manager без подъёма окон |
| `mundus-review` | Ревью: две оси, чеклисты, известный долг |

У каждого скилла есть `references/` с материалом, который не должен раздувать
основной текст: кандидаты в линты, рецепты проб, антипаттерны и известный долг.

## Источники

- Корневой `AGENTS.md`, `core/crates/kernel/AGENTS.md`, `docs/write-boundary.md`
  и скрипты `scripts/check-*.mjs`: единственные источники правил. Скиллы на них
  ссылаются, а не пересказывают.
- Плагин pstack (69 скиллов) и его маппинг для Vibe
  `skills/poteto-mode/references/vibe-tools.md`.
- https://github.com/agnogad/ohmyrust и
  https://github.com/morganlinton/BeautifulRust: линты, антипаттерны, структура
  ревью. Выжимка в `mundus-rust-conventions/references/lint-proposals.md` и
  `mundus-review/references/anti-patterns.md`.
- Трейсы прошлых сессий в `.audit/` (61 файл: чек-листы, TSV-трейлы решений,
  дизайн-доки) и домашние скиллы в `~/.agents/skills/`.

## Статус

Дайджест трейсов из `.audit/` и домашних скиллов собирается отдельным
research-агентом. После него появится `references/session-lessons.md` с повторяющимися
уроками прошлых сессий, и набор будет сверен с ним. До этого момента набор покрывает
конвенции репозитория и внешние источники.

## Как добавлять скиллы

По правилам `vibe:skill-creator`: папка с именем скилла, `SKILL.md` с frontmatter
`name` и `description`, имя совпадает с именем папки. Не дублируй правила, которые
уже живут в `AGENTS.md`, `[workspace.lints]` или скриптах гейтов: закодируй урок в
структуре, а не в прозе.
