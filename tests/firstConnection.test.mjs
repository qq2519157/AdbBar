import test from 'node:test';
import assert from 'node:assert/strict';
import { firstConnection, splitAddress } from '../src/lib/firstConnection.ts';

const address = '192.0.2.1:37001';
for (const [title, saved, saveError, connectError, expected, calls] of [
  ['save before first connect', false, null, null, 'connected', ['save', address]],
  ['use existing entry without saving', true, null, null, 'connected', [address]],
  ['accept exact duplicate from stale list', false, `Device ${address} already exists`, null, 'connected', ['save', address]],
  ['do not connect after save failure', false, 'disk full', null, 'saveFailed', ['save']],
  ['do not swallow unrelated duplicates', false, 'file already exists', null, 'saveFailed', ['save']],
  ['report connection failure without retrying', false, null, 'refused', 'connectFailed', ['save', address]],
]) {
  test(title, async () => {
    const log = [];
    const result = await firstConnection(address, saved, async () => {
      log.push('save');
      if (saveError) throw saveError;
    }, async (target) => {
      log.push(target);
      if (connectError) throw connectError;
      return `connected to ${target}`;
    });
    assert.deepEqual(log, calls);
    assert.equal(result.kind, expected);
    if (expected !== 'connected') assert.equal(result.error, connectError ?? saveError);
  });
}

test('use the advertised connect port rather than the default port', () => {
  assert.deepEqual(splitAddress(address), { ip: '192.0.2.1', port: 37001 });
});
