---
title: Pages
description: Keep the trackers, dashboards and reports Nod makes as pages you open from the sidebar, and let a schedule keep them current. This page describes a fork of Nod.
sidebar:
  order: 11
---

:::note
Pages are part of [mohamed0s/nod](https://github.com/mohamed0s/nod), a fork of Nod. Nod from n8n doesn't have them.
:::

**Artifacts** in the sidebar has two tabs. **Files** lists every file Nod published and has search, sorting, a grid or list layout, a filter by type, a preview panel, kept versions and delete. Selecting a file opens it over the whole page, **Show artifacts** in its toolbar keeps it in a side panel, and **⋯** on a card holds **Delete**. **Pages** keeps HTML pages Nod made for you, such as a tracker it refreshes every morning, a dashboard or a report you'll come back to.

In the desktop app, a file's download button saves it to your Downloads folder and names the saved file, with **Open** and **Show in folder**. See [Saving and opening files](/deploy/desktop-app/#saving-and-opening-files).

Nod updates the same page instead of sending a new file in chat each time, and each page keeps its last 10 versions.

## Ask for a page

Ask in chat, for example "make a page that tracks my reading list and update it every morning". Nod builds the page as one HTML file and publishes it to **Pages**. When you ask for a change, Nod updates the page with the same name, or the page that [used to have it](#renamed-pages).

A [schedule](/use/schedules/) that keeps a page current gathers fresh data on each run and publishes the page again. If nothing changed, the page gets no new version.

You can also keep an HTML file Nod shared in chat. Open the file, then select **Keep in Pages** in the file panel. Nod adds that file as a new page, and **Open in Pages** takes you to it. If you delete the file later under **Files**, the page goes too.

## The Pages tab

The list shows when each page last changed, and whether that was in chat, by a schedule or by you. Select a page to see it in the panel beside the list. The panel can also show the page's code, copy it, download it and add it to a message.

The menu on each page has these actions:

- **Open chat** or **Open schedules** goes to the main chat or to your schedules, depending on which published the page last.
- **History** lists the kept versions. **View** shows one, and **Make it the current version** brings an earlier one back as a new version. If Nod publishes a newer version at the same moment, Nod doesn't change the page and asks you to try again.
- **Rename** changes the page's name. A schedule that still uses the old name keeps updating the same page. See [Renamed pages](#renamed-pages).
- **Archive** moves a page under **Archived**. Nod can't update an archived page until you select **Unarchive**. If a schedule still publishes that name, its next run makes a new page, unless another open page used to have the name.
- **Delete** removes the page and its history from **Pages**. The files stay under **Files** until you delete them there.

The list and the open page update by themselves when Nod publishes a new version.

### Renamed pages

Nod finds the page to update by its name. Each page remembers its last 10 earlier names, so an update sent under an old name still reaches the page, and the page keeps the name you gave it.

- A page that has the name now always comes first. If several open pages used to have it, Nod updates the one that gave it up last.
- If you ask for a new page under an old name, Nod updates the renamed page instead. Pick a name that page hasn't used. To undo the update, restore the earlier version from **History**.
- **Keep in Pages** always adds a new page, even under an old name.
- Deleting a page also deletes its old names.
- If you renamed a page before Nod remembered old names, Nod doesn't know its earlier name. Rename the page back to the old name, then to the new one. If a second page with the old name already exists, delete or archive it, because the page that has the name now comes first.

## What a page can do

A page shows in the same [sandbox](/trust/security-model/) as an HTML file in chat. Its scripts run apart from Nod, your sign-ins and your files.

- **No network.** A page can't load scripts, fonts, images or data from the internet, so Nod puts everything into the file. Charts drawn in the page work.
- **Read-only.** Forms don't submit, and nothing a page saves is kept.
- **Links.** When you click in a page, it can open a public `https://` address written in the page's own file, in a new browser tab, or in your default browser in the desktop app. A page can't open an address it builds while it runs, a local or private address, an `http://` address or Nod itself, and it can't open anything without your click. Links within the page move to their place. Other links, such as email links, don't open. If a page tries to load a website in its place, Nod stops showing it.
- **Light and dark.** Pages follow your computer's light or dark setting.

## Who can change pages

| Change                    | Who                                                                                                                                             |
| ------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------- |
| Anything on the Pages tab | You                                                                                                                                             |
| Make or update a page     | Nod and your other bots, in chats, in tasks you asked for, in work one bot hands to another, and in your schedules                              |
| Read a page               | You. Nod has no tool that opens a saved page. To have Nod work from what a page shows, open the page and select **Add to message** in the panel |

Pages are your own private records, so publishing one skips the [trust check](/trust/). A page grants no permission: Nod treats what it shows as data, like any other content.

## What stays private

- Pages are saved in Nod's database and file storage on the computer that runs Nod, never in the code or on GitHub.
- Nod's guide for pages tells it never to put passwords, codes, card details or keys in a page.

## Related resources

- [Schedules](/use/schedules/)
- [Workspace](/use/workspace/)
- [Untrusted content](/trust/untrusted-content/)
