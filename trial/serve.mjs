// Serves the files of the trial release and notes who asks: node serve.mjs <folder> <log>
import { appendFileSync, createReadStream, existsSync, statSync, writeFileSync } from "node:fs";
import { createServer } from "node:http";
import { basename, join } from "node:path";
const [folder, log] = process.argv.slice(2);
writeFileSync(log, "");
createServer((request, response) => {
  appendFileSync(log, `${request.url}\n`);
  const file = join(folder, basename(decodeURIComponent(request.url)));
  if (!existsSync(file)) return response.writeHead(404).end();
  response.setHeader("Content-Length", statSync(file).size);
  createReadStream(file).pipe(response);
}).listen(8765, "127.0.0.1");
