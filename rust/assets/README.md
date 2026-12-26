# Bundled fonts

## Fontsource

The files in [fonts/](fonts/) are unmodified copies from the npm registry,
all at version **6.0.0** under the SIL Open Font License 1.1.
Each filename stem below is the package name without its scope.
For each variable family, the package is `@fontsource-variable/<stem>` and
the file is `files/<stem>-latin-wght-normal.woff2`. For IBM Plex Mono use
`@fontsource/ibm-plex-mono` and `files/ibm-plex-mono-latin-400-normal.woff2`.
Each package's `LICENSE` is copied as `<stem>-OFL.txt`. The binary serves
the selected families' notices at `/assets/<stem>-OFL.txt`.

| Stem | Normal weights | SHA-256 of WOFF2 |
|---|---|---|
| bodoni-moda | 400–900 | `7cb83a3ba9dbfecda47e42594b402aec303571e8a406bc27da4d329b64bde82f` |
| cormorant-garamond | 300–700 | `52606a415b498264cff191cc252eefe222a114859f6e158e008abde16c9673c8` |
| dm-sans | 100–1000 | `b5f52e5eba8007b16858c9ef7768bbc3aa6a63e8a516ff2a940fe7b0d29ef82b` |
| ibm-plex-mono | 400 | `b398bb9ac5851a7f30984dc501741f90fe57ee6d33280d5c9d7ee9bc63ca11c8` |
| libre-baskerville | 400–700 | `21e9074a8cf0f25b73cf55e131cf330a84ebb7e0c61d05954009595b3f0aa01e` |
| lora | 400–700 | `63ad4ba5631b8c28f22fd94c3e2f04a4459b8a3666f3e21d80a66be6d8f2ffa9` |
| manrope | 200–800 | `8f0d4877beac82c6ff9ebc3ea7192e5e711aec7dd6dce36fb82f1461544c4a46` |
| nunito-sans | 200–1000 | `d0686de55888d5c3e3cfb050796bd6514610cbe42a20484652caf08405b2083b` |
| playfair-display | 400–900 | `d1e6e8879234c4b4d0e8311efff65387000120213a8bf11ec6d0f6623c5fe718` |
| source-sans-3 | 200–900 | `841377d394fe8c0f266dd2d9e2b14d7a646f933b41dacc46aedf087f620d390b` |
| space-grotesk | 300–700 | `60dd6df65281077b6703b554e80d1372da76b03c80c15611e208d2a88c5bb31e` |

## Inter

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
