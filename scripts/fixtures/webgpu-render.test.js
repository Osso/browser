const assert = require('node:assert/strict');
const { readFileSync } = require('node:fs');
const test = require('node:test');
const { runInNewContext } = require('node:vm');

const html = readFileSync(require.resolve('./webgpu-render.html'), 'utf8');
const [, script] = html.match(/<script>([\s\S]*?)<\/script>/);

async function failureStatus(gpu) {
  const elements = { frame: {}, status: {}, detail: {} };
  await runInNewContext(script, {
    document: { getElementById: id => elements[id] },
    navigator: { gpu },
    setTimeout: callback => setTimeout(callback, 10),
    clearTimeout,
  });
  return elements.status.textContent;
}

const rejected = () => Promise.reject(new Error('denied'));
const pending = () => new Promise(() => {});
const unavailable = () => Promise.resolve(null);
const gpuWithDeviceRequest = requestDevice => ({
  requestAdapter: async () => ({ requestDevice }),
});

for (const [name, gpu, expected] of [
  ['missing API', undefined, 'FAIL WEBGPU UNAVAILABLE'],
  ['null adapter', { requestAdapter: unavailable }, 'FAIL ADAPTER UNAVAILABLE'],
  ['rejected adapter', { requestAdapter: rejected }, 'FAIL ADAPTER REJECTED: denied'],
  ['null rejection', { requestAdapter: () => Promise.reject(null) }, 'FAIL ADAPTER REJECTED: null'],
  ['pending adapter', { requestAdapter: pending }, 'FAIL ADAPTER TIMEOUT'],
  ['null device', gpuWithDeviceRequest(unavailable), 'FAIL DEVICE UNAVAILABLE'],
  ['rejected device', gpuWithDeviceRequest(rejected), 'FAIL DEVICE REJECTED: denied'],
  ['pending device', gpuWithDeviceRequest(pending), 'FAIL DEVICE TIMEOUT'],
]) {
  test(name, async () => {
    assert.equal(await failureStatus(gpu), expected);
  });
}
