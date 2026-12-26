// Genera los assets binarios del logo de Cattho a partir de los SVG fuente
// (cattho-icon.svg y cattho-mark.svg, producidos por gen_logo.py):
//
//   assets/logo/cattho-icon-256.png   icono para Linux / lanzadores / documentación
//   assets/logo/cattho-icon-512.png   icono en alta densidad
//   assets/logo/cattho-icon.ico       icono multirresolución del .exe (Windows)
//   assets/logo/cattho-icon-64.rgba   RGBA crudo para tao::icon::Icon::from_rgba (ventana)
//   assets/logo/cattho-icon-256.rgba  RGBA crudo para tao::icon::Icon::from_rgba (taskbar/Linux)
//
// Uso (desde cualquier carpeta):
//   cd scripts/logo && npm install && npm run build

import { Resvg } from "@resvg/resvg-js";
import pngToIco from "png-to-ico";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const outDir = path.resolve(here, "..", "..", "assets", "logo");
const iconSvg = fs.readFileSync(path.join(outDir, "cattho-icon.svg"), "utf8");

function render(svg, size) {
  const resvg = new Resvg(svg, {
    fitTo: { mode: "width", value: size },
    font: { loadSystemFonts: false },
  });
  return resvg.render();
}

// resvg entrega `.pixels` con alfa premultiplicado; `tao::icon::Icon::from_rgba` y GTK
// esperan RGBA recto (el mismo que sale del PNG). Deshacemos la premultiplicación.
function straightRgba(pixels) {
  const out = Buffer.alloc(pixels.length);
  for (let i = 0; i < pixels.length; i += 4) {
    const a = pixels[i + 3];
    if (a === 0) continue;
    if (a === 255) {
      out[i] = pixels[i];
      out[i + 1] = pixels[i + 1];
      out[i + 2] = pixels[i + 2];
    } else {
      const k = 255 / a;
      out[i] = Math.min(255, Math.round(pixels[i] * k));
      out[i + 1] = Math.min(255, Math.round(pixels[i + 1] * k));
      out[i + 2] = Math.min(255, Math.round(pixels[i + 2] * k));
    }
    out[i + 3] = a;
  }
  return out;
}

// PNG para Linux / documentación (render nativo a cada tamaño, sin reescalado).
for (const size of [256, 512]) {
  const file = path.join(outDir, `cattho-icon-${size}.png`);
  fs.writeFileSync(file, render(iconSvg, size).asPng());
  console.log("png ", path.basename(file), `${size}x${size}`);
}

// RGBA crudo para incrustar con include_bytes! y construir el Icon de tao en tiempo de ejecución.
for (const size of [64, 256]) {
  const img = render(iconSvg, size);
  const rgba = straightRgba(img.pixels);
  const file = path.join(outDir, `cattho-icon-${size}.rgba`);
  fs.writeFileSync(file, rgba);
  console.log("rgba", path.basename(file), `${size}x${size}`, `${rgba.length} bytes`);
}

// ICO multirresolución para el recurso del ejecutable de Windows.
const icoSizes = [16, 24, 32, 48, 64, 256];
const pngs = icoSizes.map((size) => render(iconSvg, size).asPng());
const ico = await pngToIco(pngs);
fs.writeFileSync(path.join(outDir, "cattho-icon.ico"), ico);
console.log("ico ", "cattho-icon.ico", `tamaños: ${icoSizes.join(", ")}`, `${ico.length} bytes`);
