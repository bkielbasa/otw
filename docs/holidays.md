# Public holidays

The clock's calendar can mark public holidays (Settings, Date and time,
Calendar and clocks: "Show public holidays", off by default). A holiday's
day has a bar under its number and the weekend's colour; its name follows
the date in the chosen day's line and in what a screen reader says
("Friday, 25 December 2026, Christmas Day").

The rules are `crates/otw-win32-core/src/win32/clock/holidays.rs`, worked
out for each year from 2000 on. They are OTW's own, written as code from
each country's law (public facts); no holiday data set is copied, and
nothing is taken from Windows or Microsoft.

## Regions and sources

| Region | Codes | Source of the rules |
|---|---|---|
| France | `FR` | Code du travail, article L3133-1 |
| Germany | `DE` (national days), `DE-BW` ... `DE-TH` (the 16 states) | Einigungsvertrag (German Unity Day) and each state's Feiertagsgesetz; Reformation Day in Bremen, Hamburg, Lower Saxony and Schleswig-Holstein from 2018, everywhere in 2017; International Women's Day in Berlin from 2019 and Mecklenburg-Vorpommern from 2023; World Children's Day in Thuringia from 2019; Berlin's Day of Liberation in 2020 and 2025 |
| Greece | `GR` | Law 1157/1981 and the public sector's days off |
| Poland | `PL` | Ustawa z dnia 18 stycznia 1951 r. o dniach wolnych od pracy, as amended (Epiphany from 2011, Christmas Eve from 2025); the act of 2018 for 12 November 2018 |
| United Kingdom | `GB-EAW` (England and Wales), `GB-SCT`, `GB-NIR` | Banking and Financial Dealings Act 1971, St Andrew's Day Bank Holiday (Scotland) Act 2007, and the royal proclamations that moved or added days (2002, 2011, 2012, 2020, 2022, 2023) |
| United States | `US` (federal) | 5 U.S.C. 6103 (Juneteenth from 2021) and Executive Order 11582 (a Saturday's holiday kept on the Friday before, a Sunday's on the Monday) |

Codes are ISO 3166 (and BS 6879's `GB-EAW`).

## The rules

A rule is one of: a fixed date; the nth (or last) weekday of a month; a
day counted from Easter, Western (the Gregorian computus) or Orthodox
(the Julian computus, moved to the Gregorian calendar); the last weekday
before a date (Saxony's Day of Repentance and Prayer, the Wednesday
before 23 November); or a day of one year. A rule can hold from a year
on, skip years (the UK's Spring bank holiday in jubilee years), and hold
in some regions of its country only.

On a weekend, a US federal holiday is also kept on the Friday before or
the Monday after ("Independence Day (observed)"), and a UK bank holiday
that the law moves gets a substitute day on the next weekday that is not
already a holiday ("Boxing Day (substitute day)"). Germany, France,
Poland and Greece move nothing.

## Which region

The user's choice, kept under their key in `Software\OTW\Clock`
(`Holidays`, `HolidayRegion`). Until they choose, the country of their
time zone's main city (CLDR's territory for the IANA zone, see
docs/time-zones.md): Pacific Standard Time gives the US, Central European
Standard Time Poland, GMT Standard Time England and Wales. The user's own
region setting (#22) will take that place once there is one.

## Known limits

- Countries other than those above have no rules yet, and Swiss cantons,
  Alsace-Moselle's two extra days, and days that hold in parts of a state
  only (Corpus Christi in parts of Saxony and Thuringia, Assumption Day in
  Bavaria's Catholic communities) are not there.
- Greece's Labour Day, moved by decision in some years when it falls in
  Easter week, stays on 1 May.
- One-off days decided later (a state funeral, a jubilee) come with an
  update of OTW.
