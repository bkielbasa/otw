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
| Australia | `AU` (the days every state keeps), `AU-NSW`, `AU-QLD`, `AU-VIC`; from 2020 | New South Wales' Public Holidays Act 2010 (and the orders for the Monday after Anzac Day in 2026 and 2027), Queensland's Holidays Act 1983, Victoria's Public Holidays Act 1993; the National Day of Mourning of 22 September 2022 |
| Austria | `AT` | Feiertagsruhegesetz 1957, section 1 |
| Canada | `CA` (federal), `CA-AB`, `CA-BC`, `CA-MB`, `CA-NB`, `CA-NL`, `CA-NS`, `CA-ON`, `CA-PE`, `CA-QC`, `CA-SK` | Canada Labour Code, section 166 (general holidays; the National Day for Truth and Reconciliation from 2021) for `CA`; each province's employment standards law for its own: Alberta's Employment Standards Code, British Columbia's Employment Standards Act (Family Day from 2013, on the third Monday from 2019; 30 September from 2023), Manitoba's Employment Standards Code (Louis Riel Day from 2008; 30 September from 2024), New Brunswick's Employment Standards Act (Family Day from 2018), Newfoundland and Labrador's Labour Standards Act, Nova Scotia's Labour Standards Code (Heritage Day from 2015), Ontario's Employment Standards Act, 2000 (Family Day from 2008), Prince Edward Island's Employment Standards Act (Islander Day from 2009; 30 September from 2022), Quebec's Act respecting labour standards and National Holiday Act (National Patriotes' Day from 2003), The Saskatchewan Employment Act (Family Day from 2007); the Holidays Act for Canada Day on a Sunday |
| France | `FR`, `FR-6AE` (Alsace), `FR-57` (Moselle) | Code du travail, article L3133-1; in Alsace and Moselle also article L3134-13 (Good Friday, 26 December) |
| Germany | `DE` (national days), `DE-BW` ... `DE-TH` (the 16 states); parts of states: `DE-BY-AUG` (Augsburg), `DE-BY-CATH` (Bavaria's mostly Catholic communities), `DE-SN-CC` and `DE-TH-CC` (the communities of Saxony and Thuringia that keep Corpus Christi) | Einigungsvertrag (German Unity Day) and each state's Feiertagsgesetz; Reformation Day in Bremen, Hamburg, Lower Saxony and Schleswig-Holstein from 2018, everywhere in 2017; International Women's Day in Berlin from 2019 and Mecklenburg-Vorpommern from 2023; World Children's Day in Thuringia from 2019; Berlin's Day of Liberation in 2020 and 2025; Bavaria's FTG article 1 (Assumption Day in communities with a mostly Catholic population, Augsburg's Peace Festival on 8 August), Saxony's SächsSFG section 1 and its ordinance, Thuringia's ThürFtG section 2 (Corpus Christi) |
| Greece | `GR` | Law 1157/1981 and the public sector's days off; Labour Day moved out of Easter week by the Minister of Labour's decision in 2013 (9280/196, FEK B 774: 7 May), 2016 (12618/288, FEK B 826: 3 May), 2021 (4 May) and 2024 (7 May) |
| Ireland | `IE` | Organisation of Working Time Act 1997, Schedule 2, as amended (St Brigid's Day from 2023; 18 March 2022) |
| Italy | `IT` | Legge 260/1949 as amended by Legge 54/1977 and DPR 792/1985; Legge 336/2000 (2 June from 2001, before it the first Sunday of June); Legge 151/2025 (4 October from 2026); the law of 2011 for 17 March 2011 |
| Japan | `JP` | Act on National Holidays (Law 178 of 1948) as amended: the Happy Monday laws (Coming of Age Day and Sports Day from 2000, Marine Day and Respect for the Aged Day from 2003), Showa Day and Greenery Day from 2007, Mountain Day from 2016, the Emperor's Birthday of each reign, the special laws for 2019 and for the Olympics' days of 2020 and 2021; the substitute holiday (article 3(2)) and the citizens' holiday (article 3(3)) |
| Netherlands | `NL` | Algemene termijnenwet, article 3 (King's Day from 2014, Queen's Day before; on a Sunday the Saturday before) |
| Poland | `PL` | Ustawa z dnia 18 stycznia 1951 r. o dniach wolnych od pracy, as amended (Epiphany from 2011, Christmas Eve from 2025); the act of 2018 for 12 November 2018 |
| Spain | `ES` (national days) | Real Decreto 2001/1983, article 45, and the Estatuto de los Trabajadores, article 37.2: the days no community may replace |
| Switzerland | `CH-BE`, `CH-BS`, `CH-GE`, `CH-TI`, `CH-VD`, `CH-ZH` | The Federal Constitution, article 110 (1 August), and each canton's law on public holidays: Zurich's Ruhetags- und Ladenöffnungsgesetz, Bern's Gesetz über die Ruhetage, Basel-Stadt's Ruhetagsgesetz, Geneva's Loi sur les jours fériés, Vaud's and Ticino's lists of official holidays |
| United Kingdom | `GB-EAW` (England and Wales), `GB-SCT`, `GB-NIR` | Banking and Financial Dealings Act 1971, St Andrew's Day Bank Holiday (Scotland) Act 2007, and the royal proclamations that moved or added days (2002, 2011, 2012, 2020, 2022, 2023) |
| United States | `US` (federal) | 5 U.S.C. 6103 (Juneteenth from 2021) and Executive Order 11582 (a Saturday's holiday kept on the Friday before, a Sunday's on the Monday) |

Codes are ISO 3166 (and BS 6879's `GB-EAW`); a part of a German state
has OTW's own code, its state's and a suffix (`DE-BY-AUG`), and keeps
its state's days and its own.

## The rules

A rule is one of: a fixed date; the nth (or last) weekday of a month,
or days after it (Geneva's Fast, the Thursday after the first Sunday of
September); a day counted from Easter, Western (the Gregorian computus)
or Orthodox (the Julian computus, moved to the Gregorian calendar); the
last weekday before a date (Saxony's Day of Repentance and Prayer, the
Wednesday before 23 November; Canada's Victoria Day, the Monday before
25 May); a date unless it is a Sunday, then the Saturday before (the
Netherlands' King's Day); a date if it is a Friday, else the month's
first Monday (Ireland's St Brigid's Day); Japan's equinox days, from the
formula int(20.8431 + 0.242194 (y - 1980) - int((y - 1980) / 4)) for
March and the same with 23.2488 for September (valid 1980 to 2099); or a
day of one year. A rule can hold from a year
on, skip years (the UK's Spring bank holiday in jubilee years), and hold
in some regions of its country only.

On a weekend, a US federal holiday is also kept on the Friday before or
the Monday after ("Independence Day (observed)"), and a UK bank holiday
that the law moves gets a substitute day on the next weekday that is not
already a holiday ("Boxing Day (substitute day)"); Australia's states do
the same for New Year's Day, Australia Day, Christmas and Boxing Day.
Canada Day (and Quebec's National Holiday, and Queensland's Anzac Day)
on a Sunday is also kept on the Monday. In Japan a holiday on a Sunday
gives a substitute holiday on the next day that is not a holiday (from
2007; before, the Monday), and a day between two holidays is a
citizens' holiday (before 2007 not on a Sunday). Ireland moves nothing:
its Act gives an employee another benefit instead. The other countries
move nothing.

## Which region

The user's choice, kept under their key in `Software\OTW\Clock`
(`Holidays`, `HolidayRegion`). Until they choose, the country of their
time zone's main city (CLDR's territory for the IANA zone, see
docs/time-zones.md): Pacific Standard Time gives the US, Central European
Standard Time Poland, GMT Standard Time England and Wales. The user's own
region setting (#22) will take that place once there is one.

## Known limits

- Countries other than those above have no rules yet.
- Australia: only New South Wales, Queensland and Victoria (the other
  states and territories are not there yet), from 2020 on; Victoria's
  Friday before the AFL Grand Final (set each year) and Queensland's
  Christmas Eve evening and Royal Queensland Show day (part of a day, or
  of the state) are left out.
- Canada: the three territories are not there; Quebec's Good Friday
  stands for "Good Friday or Easter Monday", the employer's choice.
- Spain: the communities' days are set each year by decree (and a
  community may move a national day that falls on a Sunday), so only
  the national days that cannot be replaced are given; Epiphany, Holy
  Thursday, Easter Monday, 19 March and 25 July, which a community may
  swap, are not.
- Switzerland: six cantons (Basel-Stadt, Bern, Geneva, Ticino, Vaud,
  Zurich); the other twenty are not there yet, nor local days
  (Zurich's Sechseläuten and Knabenschiessen afternoons).
- Parts of German states and Alsace-Moselle are regions of their own:
  OTW does not know which community the user is in. In Alsace and
  Moselle Good Friday is by the law a holiday only in communes with a
  Protestant or mixed church; it is shown for the whole region.
- Greece's Labour Day stays on 1 May in a year whose decision is not
  written here yet (2005, and years to come).
- One-off days decided later (a state funeral, a jubilee) come with an
  update of OTW.
