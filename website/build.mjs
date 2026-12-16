// Build the static site in build/website from website/public, docs/images and crates/takewise/Cargo.toml.
import { cpSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { fileURLToPath } from "node:url";

const at = (path) => fileURLToPath(new URL(path, import.meta.url));
const cargo = readFileSync(at("../crates/takewise/Cargo.toml"), "utf8");
const version = /^version = "([\d.]+)"$/m.exec(cargo)?.[1];
if (!version) throw Error("crates/takewise/Cargo.toml has no version");

const out = at("../build/website");
rmSync(out, { recursive: true, force: true });
cpSync(at("public"), out, { recursive: true });

// Reuse app artwork and screenshots from docs/images so Git holds one copy.
const images = [
  "icon.png",
  "social-preview.png",
  "video.webp",
  "recording.png",
  "takes.png",
  "audio-panel.png",
  "export.png",
  "setup-voice.png",
  "setup-room.png",
];
mkdirSync(`${out}/images`, { recursive: true });
for (const name of images) {
  cpSync(at(`../docs/images/${name}`), `${out}/images/${name}`);
}

for (const page of ["index.html"]) {
  const path = `${out}/${page}`;
  writeFileSync(path, readFileSync(path, "utf8").replaceAll("{{version}}", version));
}
console.log(`Built the website for Takewise ${version} in build/website`);
