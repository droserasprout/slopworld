import assert from 'node:assert/strict';
import test from 'node:test';
import {mountCoreShaders} from '../../runtime/wwwroot/core-shaders.js';

test('shader enumeration exposes sizes and first successful reads retain binary contents', () => {
  const files = new Map(), requests = [];
  const fs = {mkdirTree() {}, createFile(parent, name) {
    const node = {};
    files.set(parent + '/' + name, node);
    return node;
  }};
  mountCoreShaders(fs, [['Data/Core/Shaders/fx #1', 2], ['Rendering/Shaders/other', 5]], url => {
    requests.push(url);
    return requests.length === 1 ? Uint8Array.of(0) : Uint8Array.of(0, 255);
  });
  const shader = files.get('/Data/Core/Shaders/fx #1');
  assert.equal(shader.usedBytes, 2);
  assert.deepEqual(requests, []);
  assert.throws(() => shader.contents, /Incomplete shader/);
  assert.deepEqual(shader.contents, Uint8Array.of(0, 255));
  assert.equal(shader.contents, shader.contents);
  assert.deepEqual(requests, Array(2).fill('./assets/shaders/Data/Core/Shaders/fx%20%231'));
});
