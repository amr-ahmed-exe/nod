---
title: Your ego lite browser
description: Let Nod work in the ego lite browser installed on your computer, with your sign-ins, when you ask in chat.
sidebar:
  order: 8
---

Nod can work in your own ego lite browser, with the accounts signed in there. Ego lite is a browser, not an agent: the model you picked in Nod does the thinking.

It is off until you turn it on, and it works only in the Nod desktop app on Windows.

## Turn it on

1. Install ego lite and check that the `ego-browser` command works.
2. In Nod, open **Settings → Computer use** and turn on **Use my ego lite browser**. The switch shows only when Nod finds `ego-browser`.

## Ask for it

Type `/ego-browser` and your request, or mention ego lite, for example "open ego lite and look up the Nile in an encyclopedia". Nod loads the ego lite browser only for requests that name it, so a normal chat is not affected. A job that is already open stays loaded in that chat.

Each chat job gets its own task space in ego lite, named **Nod** and a short code. Nod does not list or touch pages you opened yourself. When the job is done, Nod closes its space, and keeps the result page only when you should see it.

## Cards

The first visit to each site in a job waits on a card. It says the page opens in **your signed-in ego lite** and names the exact site. A page on a site you have not allowed in this job is not read, even after a redirect or a link.

| Step                                               | Card                        |
| -------------------------------------------------- | --------------------------- |
| Read, scroll, reload, switch tab, wait, screenshot | None, on a site you allowed |
| First visit to a site                              | Yes                         |
| Click, type, fill, press, select, hover, drag      | Yes, every time             |
| Answer a page dialog                               | Yes, every time             |
| Click a position from a screenshot                 | Yes, with the spot marked   |

A card is tied to the page address and the control as they were when Nod asked. If either changed, Nod does nothing and says so. Nod never repeats a step. A step that got no answer, or that **Stop** cut off, is shown as uncertain.

A click by position needs a screenshot from the same job. Nod refuses it if the page address, the window size or the scroll position changed since that screenshot.

## Take over

Take control of the window in ego lite at any time. Nod stops and tells you, and it works again only after you say "continue". For a sign-in, a CAPTCHA or a code, Nod hands the window to you and ends its turn. Nod never solves a CAPTCHA.

## What Nod reads

Page text reaches the model as untrusted data and never counts as your words. It counts as private data too, so later in the same request Nod opens only addresses you wrote or a web search showed.

Nod removes card numbers, passwords, codes and secret keys before the model sees a page. On a page with a password, code or card field or a sign-in address, Nod takes no screenshot. It does not type into those fields either. These checks are best effort. A password field inside a frame from another site is not detected.

Local and private addresses, password managers and sites on your Keep Out list are refused.

## Limits

- **Only work you start in chat.** Schedules, background tasks, chat apps and other bots cannot use it.
- **Fewer actions.** Running a script on a page, downloads, uploads, checkbox actions, back and forward are not available. Use a click where you can.
- **An idle job ends after an hour.** With no step for an hour, the allowed sites are forgotten and the next visit needs a new card. Nod leaves its space open in ego lite.
- **Restarting Nod or clearing the chat ends the job.** Ask again afterwards.
- **Windows only.** Other systems and the hosted server do not have this.

## How it works

Nod ships one fixed driver script. For each step it runs `ego-browser nodejs` with that script and passes the step as data, never as code. The script accepts only the actions in the table above, plus handing the window to you and finishing. To check a card against the page, it reads the named control and looks for password, code and card fields.

The process gets a cleared environment with no Nod key or provider key. **Stop** and the time limit end it, and leave your ego lite open.

## Related resources

- [Your Chrome browser](/connect/personal-chrome/)
- [Nod's browser](/use/browser/)
- [Approvals](/trust/approvals/)
- [Untrusted content](/trust/untrusted-content/)
