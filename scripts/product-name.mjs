import { readFileSync, writeFileSync } from "node:fs";

const name = process.argv[2]?.trim();
if (process.argv.length !== 3 || !name || !/^[\p{L}\p{N}][\p{L}\p{N} ._-]{0,47}$/u.test(name) || name.endsWith(".")) {
  throw Error("请提供一个以字母、汉字或数字开头的名称，可包含空格、点、连字符或下划线。");
}
const file = "src-tauri/tauri.conf.json";
const read = path => readFileSync(path, "utf8");
const config = JSON.parse(read(file));
const previous = config.productName;
const page = read("index.html").replace(/<title>[^<]*<\/title>/, `<title>${name}</title>`);
const docs = read("README.md").replace(/^# .+$/m, "# " + name);
const cliDocs = read("docs/cli.md").replaceAll(
  `/Applications/${previous}.app/Contents/MacOS/podcastctl`,
  `/Applications/${name}.app/Contents/MacOS/podcastctl`,
);
config.productName = name;
config.app.windows[0].title = name;
config.bundle.fileAssociations.find(item => item.ext.includes("podedit")).name = name + "项目";
writeFileSync(file, JSON.stringify(config, null, 2) + "\n");
writeFileSync("index.html", page);
writeFileSync("README.md", docs);
writeFileSync("docs/cli.md", cliDocs);
