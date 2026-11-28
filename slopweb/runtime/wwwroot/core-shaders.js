// Verse and Waylith open shaders synchronously. Keep MEMFS metadata available
// to stat/readdir and materialize a file only when MEMFS accesses its contents.
export function mountCoreShaders(fs, catalog, read = readBinaryFile) {
  for (const [path, size] of catalog) {
    if (!/^(Data\/Core\/Shaders|Rendering\/Shaders)\//.test(path)
        || path.split('/').some(part => !part || part === '.' || part === '..')
        || /[\\\x00]/.test(path) || /\.dll$/i.test(path)
        || !Number.isSafeInteger(size) || size < 0) throw new Error('Invalid Core shader entry');
    const split = path.lastIndexOf('/');
    const parent = '/' + path.slice(0, split);
    fs.mkdirTree(parent);
    const node = fs.createFile(parent, path.slice(split + 1), {}, true, false);
    node.usedBytes = size;
    const url = './assets/shaders/' + path.split('/').map(encodeURIComponent).join('/');
    let contents;
    Object.defineProperty(node, 'contents', {
      configurable: true,
      get() {
        if (!contents) {
          const bytes = size ? read(url) : new Uint8Array();
          if (bytes.length !== size) throw new Error('Incomplete shader: ' + path);
          contents = bytes;
        }
        return contents;
      },
      set(bytes) { contents = bytes; }
    });
  }
}

export function readBinaryFile(url) {
  const request = new XMLHttpRequest();
  request.open('GET', url, false);
  // Window synchronous XHR supports binary through this single-byte encoding.
  request.overrideMimeType('text/plain; charset=x-user-defined');
  request.send();
  if (request.status !== 200) throw new Error(url + ': HTTP ' + request.status);
  const text = request.responseText;
  const bytes = new Uint8Array(text.length);
  for (let i = 0; i < bytes.length; i++) bytes[i] = text.charCodeAt(i);
  return bytes;
}
