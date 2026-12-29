# /// script
# requires-python = ">=3.11"
# dependencies = ["fonttools[woff]==4.69.1", "py7zr==1.1.5"]
# ///
"""Writes src/features/fonts: the console's fonts, cut to Latin and the characters of the desktop build.

Run `bun run build:desktop` first, because the characters come from the texts in that build. The
sources are about 110 MB and stay in node_modules/.cache/desktop-fonts.
"""

import hashlib
import shutil
from pathlib import Path
from urllib.request import urlopen

import py7zr
from fontTools import subset
from fontTools.ttLib import TTFont
from fontTools.ttLib.scaleUpem import scale_upem
from fontTools.ttLib.tables._g_l_y_f import flagOverlapSimple
from fontTools.varLib.instancer import instantiateVariableFont

FRONTEND = Path(__file__).resolve().parents[1]
OUT = FRONTEND / "src/features/fonts"
CACHE = FRONTEND / "node_modules/.cache/desktop-fonts"
RAW = "https://raw.githubusercontent.com"
# The versions that src/fonts.css gets: Google Fonts v41 and v36, and ZeoSeven #159.
SANS = f"{RAW}/google/fonts/a85815a42757630ce188fdad368c2dfc444d4773/ofl/notosanssc"
SERIF = f"{RAW}/google/fonts/8b0a1d0f5983c89bc2b93f1b5fb55f9e252744b5/ofl/notoserifsc"
SARASA = "be5invis/Sarasa-Gothic"
SOURCES = {
    "Sans.ttf": (
        f"{SANS}/NotoSansSC%5Bwght%5D.ttf",
        "a3041811a78c361b1de50f953c805e0244951c21c5bd412f7232ef0d899af0da",
    ),
    "NotoSansSC-OFL.txt": (
        f"{SANS}/OFL.txt",
        "1c05c68c34f9708415aada51f17e1b0092d2cea709bf4a94cd38114f9e73d7d9",
    ),
    "Serif.ttf": (
        f"{SERIF}/NotoSerifSC%5Bwght%5D.ttf",
        "050080d9255a86808f2945bffac582b31ef32bc36411ce29563b4961670c66f9",
    ),
    "NotoSerifSC-OFL.txt": (
        f"{SERIF}/OFL.txt",
        "5e0da210fb04058a8c0087985d2d456b931c2579811a49655721d3cf0c36b6d6",
    ),
    "mono.7z": (
        f"https://github.com/{SARASA}/releases/download/v1.0.36/SarasaMonoSC-TTF-1.0.36.7z",
        "534f7aa6029bb8f7277fdea25ae66eee2e2f8afc1b1b1b0eaa34cdfdf22c960c",
    ),
    "SarasaMonoSC-OFL.txt": (
        f"{RAW}/{SARASA}/v1.0.36/LICENSE",
        "32c932e0dbae4f6e6386964bbc2d04178707665a05ca65cf636241af13d50a53",
    ),
}
# Latin and combining marks, punctuation, currencies and common symbols of an interface.
LATIN = set(subset.parse_unicodes(
    "0020-007E,00A0-024F,0300-036F,1E00-1EFF,2000-206F,20A0-20CF,"
    "2190-2199,2212,2215,221E,2248,2260,2264-2265,25A0-25A1,25CF,2713,2717,29F5"
)) | set(map(ord, "℅℃℉№™↩⇧⌘⌥⌃⌫⏎"))
CJK = 0x2E80


def fetch():
    CACHE.mkdir(parents=True, exist_ok=True)
    for name, (url, digest) in SOURCES.items():
        path = CACHE / name
        if not path.exists():
            with urlopen(url, timeout=90) as source, path.open("wb") as out:
                shutil.copyfileobj(source, out)
        with path.open("rb") as data:
            if hashlib.file_digest(data, "sha256").hexdigest() != digest:
                path.unlink()
                raise SystemExit(f"SHA-256 mismatch: {url}")
    if not (CACHE / "SarasaMonoSC-Regular.ttf").exists():
        with py7zr.SevenZipFile(CACHE / "mono.7z") as archive:
            archive.extract(path=CACHE, targets=["SarasaMonoSC-Regular.ttf"])


def cut(name, characters):
    font = TTFont(CACHE / name, recalcTimestamp=False)
    options = subset.Options()
    options.name_IDs = [0, 5, 13, 14]
    options.layout_features.append("tnum")
    subsetter = subset.Subsetter(options=options)
    subsetter.populate(unicodes=characters)
    subsetter.subset(font)
    return font


def save(font, name):
    font.flavor = "woff2"
    font.save(OUT / name)
    print(f"{name}: {(OUT / name).stat().st_size} bytes, {len(font.getGlyphOrder())} glyphs")


def main():
    built = list((FRONTEND / "dist-desktop/assets").glob("locales-*.js"))
    if not built:
        raise SystemExit("Run `bun run build:desktop` first.")
    used = {ord(char) for path in built for char in path.read_text() if ord(char) >= CJK}
    fetch()
    OUT.mkdir(parents=True, exist_ok=True)

    # The stylesheet declares the weights 400, 500 and 700, as the console's does.
    sans = instantiateVariableFont(cut("Sans.ttf", LATIN | used), {"wght": (400, 700)})
    save(sans, "sans.woff2")

    # Page titles are the only serif text, and they have one weight.
    serif = cut("Serif.ttf", LATIN | used)
    # Whole units round the widths of one weight. A finer grid keeps them within 1/8000 em.
    scale_upem(serif, 4000)
    serif = instantiateVariableFont(serif, {"wght": 600})
    del serif["STAT"]
    save(serif, "serif.woff2")

    # Names and code are typed by people, so Han in them comes from the system, and never from both.
    mono = cut("SarasaMonoSC-Regular.ttf", LATIN)
    # Sarasa repeats OVERLAP_SIMPLE on later points, where the bit is reserved.
    glyphs = mono["glyf"]
    for name in glyphs.keys():
        glyph = glyphs[name]
        if glyph.numberOfContours > 0:
            for i in range(1, len(glyph.flags)):
                glyph.flags[i] &= ~flagOverlapSimple
    save(mono, "mono.woff2")

    for name in SOURCES:
        if name.endswith("OFL.txt"):
            lines = (CACHE / name).read_text().splitlines()
            (OUT / name).write_text("".join(f"{line.rstrip()}\n" for line in lines))
    covered = "".join(chr(code) for code in sorted(used & sans.getBestCmap().keys()))
    (OUT / "characters.txt").write_text(covered + "\n")
    print(f"{len(covered)} Han, kana and full-width characters")


if __name__ == "__main__":
    main()
