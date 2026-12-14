# Inter

[Inter](https://github.com/google/fonts/tree/main/ofl/inter) is distributed under the [SIL Open Font License](OFL.txt).
The server embeds the license at `/assets/Inter-OFL.txt` alongside the font.

The Latin subset uses the normal face at optical size 14 and the weight range 200–500 used by the stylesheet.
The source file `Inter[opsz,wght].ttf` has SHA-256 `29160a80ff49ddcab2c97711247e08b1fab27a484a329ce8b813d820dc559031`.
To regenerate with FontTools 4.69.1 and its WOFF support, run these commands in a scratch directory.

```sh
python3 -m fontTools.varLib.instancer 'Inter[opsz,wght].ttf' opsz=14 wght=200:500 -o subset.ttf
python3 -m fontTools.subset subset.ttf --flavor=woff2 --name-IDs='*' --layout-features='*' \
  --unicodes='U+0000-00FF,U+0131,U+0152-0153,U+02BB-02BC,U+02C6,U+02DA,U+02DC,U+0304,U+0308,U+0329,U+2000-206F,U+20AC,U+2122,U+2191,U+2193,U+2212,U+2215,U+FEFF,U+FFFD' \
  --output-file=InterVariable.woff2
```
