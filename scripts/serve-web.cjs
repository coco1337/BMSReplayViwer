const { createReadStream } = require('node:fs');
const { stat } = require('node:fs/promises');
const { createServer } = require('node:http');
const path = require('node:path');

const root = path.resolve(__dirname, '..', 'web');
const types = { '.html': 'text/html; charset=utf-8', '.mjs': 'text/javascript; charset=utf-8', '.wasm': 'application/wasm' };

function webServer() {
  return createServer(async (request, response) => {
    const pathname = request.url.split('?')[0];
    const file = path.resolve(root, `.${pathname === '/' ? '/index.html' : pathname}`);
    const relative = path.relative(root, file);
    try {
      if (path.isAbsolute(relative) || relative.startsWith('..') || !(await stat(file)).isFile()) {
        response.writeHead(404).end();
        return;
      }
      response.writeHead(200, { 'Content-Type': types[path.extname(file)] || 'application/octet-stream' });
      createReadStream(file).on('error', () => response.destroy()).pipe(response);
    } catch {
      response.writeHead(404).end();
    }
  });
}

module.exports = { webServer };

if (require.main === module) {
  const port = Number(process.argv[2] || 8080);
  webServer().listen(port, '127.0.0.1', () => console.log(`http://127.0.0.1:${port}`));
}
