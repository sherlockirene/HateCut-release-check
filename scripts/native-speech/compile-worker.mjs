import { execFileSync } from "node:child_process";
import { join } from "node:path";

export function compileWorker(input, build, env = process.env) {
  execFileSync("clang++", [
    "-std=c++17", "-fobjc-arc", "-O2", "-framework", "Foundation",
    "scripts/native-speech/worker.mm", "-I" + join(input, "experiment"), "-L" + input,
    "-lsherpa-onnx-c-api", "-lonnxruntime", "-Wl,-rpath,@executable_path", "-o", join(build, "podcast-speech"),
  ], { stdio: "inherit", env });
}
