---
title: Spending and usage
description: See what Nod spends and does, set a monthly spending limit, and learn when a task checks in before it spends more.
sidebar:
  order: 8
---

Nod shows what it did in your apps, on websites, in your files and in its own settings, and which models it used. With an API connection, you can also review spending and set a monthly limit.

Nod itself doesn't charge you. Your model provider bills you for the requests Nod makes with your key or plan.

## See your spending

Open **Settings > Usage** (Ctrl+5 on Windows or Linux).

- **This month.** With an API model selected, this month's API spending against your monthly limit and a projection for the month. With a Claude plan selected, it says your usage comes from that plan.
- **Limits.** Your [monthly limit](#set-a-monthly-limit) and the [proactive work limit](#proactive-work-limit).
- **Spending history.** Select it to see what each request, task and run cost.

**Spending history** has two parts:

- **The list.** Your requests and Nod's runs, browser steps and approvals, grouped by day. Each row shows the request, when it ran, where it came from, such as **Schedule**, **Activity check** or **Task Nod started**, and what it changed.
- **The log.** Select a row to see everything Nod did for it, step by step: each model call with its model, tokens and, when it has one, its cost; each browser step with its page and outcome; each workspace command with its exit code; the other tools it used and its reply. Model calls keep the model recorded at the time, even if you change your selected model later. Long logs load as you scroll. When the request has a chat message, **Show in chat** opens it.

Workspace commands appear once in the log, with the command and its status. Select one to open its saved output. Running and interrupted commands are included. The log loads output only when you open the command. See [Watch Nod's commands](/use/workspace/#watch-nods-commands).

The on-screen list and opened logs show times in your computer's current time zone. The time zone saved in **Settings → General** still controls CSV exports, schedules, quiet hours and the monthly spending period.

With a Claude plan selected, Usage hides cost amounts, forecasts and monthly limit controls, including amounts on older API requests. Their logs still show the recorded models. With an API model selected, recorded API costs are visible again; plan usage stays labeled separately and its API-price estimate is never shown as a charge. A run that used both shows its recorded API cost, marked **API**.

In **Spending history**, scroll down to load earlier activity automatically. Select **Export** to download the full log as a CSV file: one row for every step of every request, with the time to the second in your time zone, the request, where it came from and the cost of each model call. The CSV also has **Command**, **Exit code**, **State** and **Output** columns for recorded workspace commands. Output is limited to the saved tail and can include private file content. Known secrets are removed before the command record is saved. Plan-covered and unpriced model calls leave the cost empty. When **Spending history** shows one task or run, Export downloads only its log.

A workspace command opens its saved output when it is still available. Select **Show in chat** on any step to open the message that started it.

To review or change [standing instructions](/trust/approvals/) or [rules](/trust/approvals/), ask Nod in chat.

Chat messages don't include cost or action receipts. Review spending and app actions in **Usage**. On **Scheduled**, an enabled recurring schedule shows its projected monthly cost once there's priced usage to base it on, and its details show its runs and their recorded costs. A new schedule's projection uses your other schedules' recent runs, your recent tasks, your recent requests, or the request that set it up, until it has finished runs of its own. When Nod creates a recurring schedule or changes its timing, its reply states the projection. Plan usage and unpriced runs have no recorded cost amount. If you switch a schedule from a Claude plan to a priced API model, its forecast uses recorded tokens. A run with an unknown supporting charge, such as a review, cannot be used for the forecast.

With an API model selected, a bar in **Usage** fills toward your monthly limit. Next to the total is a projection for the end of the month, such as "$25.92 projected by 31 Dec". If it is above your limit, it also says around when you would reach it. Below the bar, Usage says how much was background work: source checks, schedules and tasks Nod started, plus work that runs outside any of them, such as email checks, memory upkeep, writing style and task and schedule ideas. Every app action is recorded, reads included.

Model and schedule forecasts reuse the cost of the main model requests when the model and its recorded rates match the current choice. If the rates changed or were never saved, Nod prices those recorded tokens at the current rates, including long-context tiers. Supporting model work, such as reviews or memory updates, contributes its recorded charge or API-price estimate. A model whose catalog lists zero token rates can still have supporting costs.

A schedule forecast cannot use a run if a successful model request has no known cost and no token counts. A cancelled request with no usage does not prevent the forecast.

Older cache writes without a saved duration use the standard cache-write rate. The original amounts are available in Usage and schedule history.

To spend less on work you don't watch, choose a lighter model for schedules or for work Nod starts on its own. See [Models for each kind of work](/connect/models/#models-for-each-kind-of-work).

## How each model is priced

How Nod counts usage depends on how you pay for the model.

| You use                                                                                                            | Pricing                                      | Monthly limit | Task check-ins       |
| ------------------------------------------------------------------------------------------------------------------ | -------------------------------------------- | ------------- | -------------------- |
| A paid model through an API key or a cloud account, such as OpenAI, Anthropic, OpenRouter or Azure OpenAI          | Estimated API cost                           | Counts        | Counts               |
| A Claude plan                                                                                                      | API-price estimate of what your plan covered | Doesn't count | Counts at API prices |
| An [OpenAI-compatible model with a custom price](/connect/local-models/#set-a-models-price)                        | Estimate using your rates                    | Counts        | Counts               |
| A model with no price, such as an [OpenAI-compatible server](/connect/local-models/), a free model or a token plan | **No price**                                 | Doesn't count | Doesn't count        |

If Nod cannot save usage for a completed model request, it keeps the result. That usage is then missing from Usage and from the monthly limit.

Each usage record also keeps, for every model request of a turn, only numbers: new and cached input tokens, output tokens, request size in bytes, milliseconds to the response headers, to the first word and to the end, and the milliseconds and count of tool calls that followed. It holds no names, addresses, paths or message text, and at most 60 requests are kept per record.

Costs are Nod's estimates from each model's API price. Your provider's bill is the final word. Any request whose API price Nod doesn't know shows **No price**, on a Claude plan too.

:::caution[Some requests aren't counted]
Spoken replies, voice samples and transcription have no usage records. Neither does the short check Nod makes when you select a model. They don't count toward the monthly limit and don't stop when you reach it, so check your provider's bill.
:::

## Set a monthly limit

Nod sets a $200 monthly limit when you finish setup. If you set up Nod before it did this, you have no limit until you set one.

To change it:

1. Select an API model and open **Settings > Usage**.
2. Next to **Monthly limit**, select the amount, or **No limit**.
3. Enter an amount in US dollars, from $1 up, and select **Save**.

To remove the limit, select the amount, then **Remove limit**. Nod can't change the limit from chat.

## What happens at the limit

```mermaid
flowchart LR
  req[New request<br/>chat or background]:::accent --> check{{Spent less than<br/>the limit this month?}}
  check -- yes --> run[Nod works]:::go
  check -- no --> stop[Schedules, tasks and<br/>background work stop]:::stop
  check -- no --> ask[Nod answers your messages<br/>without any tools]:::muted
  stop -.-> lift[Next month, or you<br/>raise or remove the limit]:::muted
  ask -.-> lift
```

When the month's spending reaches your limit:

- Schedules, tasks and background work stop before Nod calls the model. Background work includes memory upkeep, chat summaries, email checks, skill reviews, first ideas and CV conversion.
- A stopped schedule shows as failed and names the limit. You get one message for each schedule, not one for each run. A one-time schedule that the limit stopped doesn't run again by itself.
- A stopped task sends one message that names the limit and stays open. Reply to it after you change the limit.
- Your messages still reach Nod, in Nod, Telegram and WhatsApp. Nod answers without tools, so it can't read your apps, browse, change files or start work. It tells you that the limit is reached. These replies use your model and are counted like any other request.
- Reading your answer to an approval and checking a model you select in **Settings** still call the model.
- Nod also checks the limit before each model call inside a running schedule or task. When the run passes the limit, Nod finishes the tool calls the model already asked for, then stops. It keeps saved pages and files, sends you the last text the model wrote, and doesn't start the run again by itself.
- A chat reply or a single model call that's already running can finish, so spending can pass the limit by that cost.
- An action you already approved still runs once.

The pause lifts at the start of next month, or as soon as you raise or remove the limit in **Usage**. Then send your request again.

If Nod can't read the limit or the month's spending, it doesn't call the model for that work and gives the reason.

Only paid usage with a known price counts toward the limit. See [How each model is priced](#how-each-model-is-priced).

Switching to a Claude plan doesn't remove an existing monthly limit or its recorded API spending. If that limit is already reached, schedules, tasks and background work stay paused, and Nod answers your messages without tools. Select an API model to review the limit in **Usage**.

## Proactive work limit

Proactive work is what Nod does before you ask: it checks your email and apps for changes and prepares useful work. It has its own $5 monthly limit, inside your normal monthly limit. It starts off for new profiles. Turn it on in **Settings → Notifications**.

To change it, open **Settings > Usage**, select the amount next to **Proactive work**, enter a new one and select **Save**. You can also say "Set my proactive work limit to $3". The minimum is $1.

The limit covers email privacy checks, source reviews, the observer, and tasks Nod starts from those changes. Plan usage counts toward this limit only at a known positive API-price estimate. A plan request without a known price does not start. Plan usage does not count toward the normal monthly spending limit. Your chat requests, schedules, and tasks keep their normal limits.

Nod reserves an estimated maximum before each model request. Parallel requests share the same limit. A request that cannot fit does not start. Usage shows held funds when the final cost is not yet recorded. An unknown model price blocks proactive work. All-zero prices also block it, because those values can mean that the price is unknown. While a model it would use has no price, proactive work doesn't start, and **Settings → Notifications** names that model. To turn it back on, choose a priced model in **Settings → Models**. Proactive work cannot generate speech.

Conservative bounds can pause proactive work before its recorded spending reaches the limit. It can continue next month, or after you raise the limit. Your normal monthly limit and task check-ins still apply.

## Task check-ins

Nod adds up what a task has spent since your last message to it. It checks the total before each model call, and before each later check the task planned, for example to see whether someone replied. When the total reaches $5, the task pauses. Nod sends you the last text the model wrote, if there is any, then a message with the amount spent, and waits for you.

- Reply to keep going, and the count starts again.
- Ask Nod to stop the task, and it closes.

The count covers the model calls recorded for every turn of the task since your last message. Usage on a Claude plan counts at the model's API price here, so plan tasks check in too, even though that usage costs you nothing extra. The message says how much of the amount your plan covered.

Nod finishes the tool calls the model already asked for before it pauses. A single model call can take the total past $5. Chat and schedules don't check in. The app has no setting for the check-in amount.

## Related resources

- [Chat with Nod](/use/chat/)
- [Telegram and WhatsApp](/use/channels/)
- [Models](/connect/models/)
- [Trust and Vault](/trust/)
