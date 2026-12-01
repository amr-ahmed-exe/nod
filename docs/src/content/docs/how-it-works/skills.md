---
title: Skills
description: Why this Rust build doesn't include a skill library or learned skills.
sidebar:
  order: 7
---

import { Aside } from '@astrojs/starlight/components';

Skills aren't available in this Rust build.

`GET /api/skills` returns an empty list. The memory view also reports `skills: []`. There is no skill folder, no guide reader and no learned-skill writer used by the agent.

<Aside type="caution" title="What that means">
The model doesn't load a task guide before it works. It uses the bot's instructions, its memory notes and the tool descriptions that ship with the server.
</Aside>

A problem that would suit a skill belongs in the bot's **Instructions** or in a note at **Settings → Memory**. See [Memory](/how-it-works/memory/).

## Related resources

- [Memory](/how-it-works/memory/)
- [The agent runtime](/how-it-works/agent-runtime/)
- [Chat with Nod](/use/chat/)
