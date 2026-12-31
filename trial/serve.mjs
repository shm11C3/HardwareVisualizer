// Serves one file as the update to $NEW: node serve.mjs <key> <file>
import { createReadStream, readFileSync, statSync } from "node:fs";
import { createServer } from "node:http";
const [key, file] = process.argv.slice(2);
const list = JSON.stringify({
  version: process.env.NEW,
  platforms: { [key]: { url: "http://127.0.0.1:8765/file", signature: readFileSync(`${file}.sig`, "utf8") } },
});
createServer((request, response) => {
  console.log(request.url);
  if (request.url === "/file") {
    response.setHeader("Content-Length", statSync(file).size);
    createReadStream(file).pipe(response);
  } else response.end(list);
}).listen(8765, "127.0.0.1");
