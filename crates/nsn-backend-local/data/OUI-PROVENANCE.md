# Provenance of `oui.tsv`

`oui.tsv` is the vendor table of the hover card's "Vendor (OUI)" source
(`docs/11` M2-T4). It is derived from the IEEE Registration Authority's three
public MAC address block listings, downloaded on **2026-12-01** (UTC):

| Registry | Source URL | Bytes | SHA-256 of the file as downloaded |
|---|---|---|---|
| MA-L (24-bit, `oui.csv`) | https://standards-oui.ieee.org/oui/oui.csv | 3886449 | `426779cb809ddfd7bbec5de7321f6cb4dff20428b9e6175dda4f2e607c23c491` |
| MA-M (28-bit, `mam.csv`) | https://standards-oui.ieee.org/oui28/mam.csv | 767032 | `acd8361f0f5e1d6c84a0475b5978bb157c6d18b9159f905b20225bc05f8c2cc4` |
| MA-S (36-bit, `oui36.csv`) | https://standards-oui.ieee.org/oui36/oui36.csv | 679830 | `564ac9391bbf4fe55e1625e29dcb9ef046e40b91e59882d9c84021b71c4eef52` |

The files are republished by the IEEE as assignments change, so a download
made later has a different SHA-256.

`oui.tsv` itself: 54,625 lines, 1,693,143 bytes, SHA-256
`d37c42ade9833f469f35e39356810553eda58fcc3f3e393bee279b077f3b36a9`.

## Format

One assignment per line, `PREFIX<TAB>ORGANISATION`. The prefix is upper-case
hex of 6, 7 or 9 digits for MA-L, MA-M and MA-S. Lines are sorted by prefix
length and then by prefix. The organisation's address column is dropped, and
runs of white space in a name are collapsed to one space. Three duplicate
prefixes in the listings collapse to one line. Assignments that the registry
lists as private read `Private`.

## Refreshing

`cargo run -p nsn-backend-local --example oui_convert -- oui.csv mam.csv oui36.csv > data/oui.tsv`
converts the three files, downloaded by hand from the URLs above. The example
does no networking. Then update this file: the date, the byte counts and the
SHA-256 sums (`sha256sum oui.csv mam.csv oui36.csv data/oui.tsv`).

## Terms

The IEEE publishes the listings for public download "in order to download the
entire public listing for a registry" (the Registration Authority's page,
https://standards.ieee.org/products-programs/regauth/, checked 2026-12-01). At
that date neither that page nor the downloaded files carry a licence text, and
no open-source licence applies to them; the page's footer reads "Copyright
2026 IEEE, all rights reserved". The data is a public registry of facts
(which organisation holds which prefix); the product bundles only the
organisation names and prefixes, and states the source here and in
`docs/01` §6. The owner decided on 2026-12-01 to bundle the IEEE registry
files on those terms (`docs/11`, Owner decisions). The alternatives refused
were Wireshark's `manuf` list (GPL-2.0) and a third-party crate repackaging
the same IEEE data.

If the IEEE publishes terms for the listings, or asks for the table to be
removed, this file and `docs/01` §6 are where the change is recorded.
