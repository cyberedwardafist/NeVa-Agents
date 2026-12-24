import test from 'node:test';
import assert from 'node:assert';
import { matchClasses, applyRules } from '../web/js/detect-rules.js';
test('aturan deteksi buatan', () => {
  assert.deepEqual(matchClasses('kalau ada cangkir'), ['cup']);
  const items = [{ kind: 'object', cls: 'cup', label: 'Cangkir' }];
  assert.deepEqual(applyRules(items, [{ name: 'Kopiku', classes: ['cup'] }]), ['Kopiku']);
  assert.equal(items[0].label, 'Kopiku');
});
