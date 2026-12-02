const assert = require('node:assert/strict');
const { readFileSync } = require('node:fs');
const test = require('node:test');
const { runInNewContext } = require('node:vm');

const html = readFileSync(require.resolve('./video.html'), 'utf8');
const [, script] = html.match(/<script>([\s\S]*?)<\/script>/);

test('reports playback only for the full-size clip after the first second', () => {
  const elements = { video: {}, state: {} };
  let update;
  runInNewContext(script, {
    document: { getElementById: id => elements[id] },
    location: { hash: '#clip.webm' },
    setInterval: callback => { update = callback; },
  });
  for (const [videoWidth, videoHeight, currentTime, expected, paused = false, seeking = false] of [
    [1280, 720, 0, 'WAITING'],
    [1280, 360, 2, 'WRONG SIZE 1280x360'],
    [640, 720, 3, 'WRONG SIZE 640x720'],
    [1280, 720, 4, 'PLAYING'],
    [1280, 720, 4, 'WAITING'],
    [1280, 720, 5, 'WAITING', true],
    [1280, 720, 8, 'WAITING', false, true],
    [1280, 720, 8.25, 'PLAYING'],
  ]) {
    Object.assign(elements.video, { videoWidth, videoHeight, currentTime, paused, seeking });
    update();
    assert.equal(elements.state.textContent, expected);
  }
});
