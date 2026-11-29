# Security

HomeKVM shares a keyboard, mouse, clipboard and files between PCs, so security problems
matter. Thank you for reporting them privately.

## Reporting a problem
Use GitHub's private vulnerability reporting: on the repository, open **Security**, then
**Report a vulnerability**
([direct link](https://github.com/saugatadatta/HomeKVM/security/advisories/new)).
Only the maintainer sees the report.

Please don't open a public issue for security problems.

A useful report includes:
- what the problem is and what an attacker could do with it
- the steps to reproduce it, and the HomeKVM version (shown at the bottom of the window)
- whether an attacker needs to be on the same network, needs a paired PC, or needs access to
  the PC itself

## What to expect
HomeKVM is maintained by one person, so responses are best effort. You'll get a reply
acknowledging the report, and you'll be told when it's fixed. Fixes ship as a new release.
HomeKVM downloads it within a day and shows **Update ready**; it's installed when you click
**Restart to update** (the Microsoft Store version updates through the Store).

## Supported versions
Only the latest release.

## What HomeKVM trusts
- **A paired PC** may type and click on this PC while you've moved the mouse onto it, or
  while it controls this PC (touching this PC's keyboard or mouse takes control back). It
  gets the clipboard you share and the files you copy while sharing is on (for an hour,
  until the next copy). It must never be able to write outside the folder you paste into,
  read files you didn't copy, or keep control after you take it back or forget it.
- **Any other device on your network** may only ask to pair. That needs your click on
  Pair on both PCs and matching codes, and it must never cost more than a bounded amount
  of memory, disk or attention.
- **Updates** are installed only when signed with HomeKVM's release key (see SIGNING.md).

## In scope
- Pairing and trust: connecting without being paired, or making the 6-digit codes match
- The encrypted connection between PCs (QUIC with TLS 1.3, pinned certificates)
- Keyboard and mouse sharing: input reaching a PC it shouldn't, getting stuck elsewhere, or
  control that can't be taken back
  (see [how the input hooks are used](README.md#how-the-keyboard-and-mouse-hooks-are-used))
- The shared clipboard and file paste: reading files that weren't copied, or writing
  outside the folder being pasted into, including by a paired PC
- Using up memory, disk or the window from a device that isn't paired
- The updater: getting HomeKVM to install something that isn't a genuine, signed release

## Out of scope
- A paired PC doing what pairing allows: typing while it's in control, or getting the
  clipboard and files you share
- Programs already running as you on the same PC (they can do anything HomeKVM can), or
  someone with admin rights on your PC
- Antivirus programs flagging the unsigned exe (code signing is in progress; see the README)
