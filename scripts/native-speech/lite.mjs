import { cpSync, unlinkSync, writeFileSync } from "node:fs";
import { join } from "node:path";

export function makeLite(full, lite) {
  cpSync(full, lite, { recursive: true, force: false, errorOnExist: true });
  for (const name of ["speech-model.int8.onnx.gz", "punctuate-punc.onnx.gz"]) {
    unlinkSync(join(lite, name));
  }
  writeFileSync(join(lite, "upstream.txt"), "v1\n");
}
if (import.meta.main) makeLite(...process.argv.slice(2));
