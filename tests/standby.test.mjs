import test from 'node:test';
import assert from 'node:assert';
import { withShortcut } from '../web/js/standby.js';
test('tambahan ikut pada pintasan', () => {
  const out = withShortcut('Hai Neva, telfon abc, nyalakan load speaker', null, null);
  assert.match(out, /Kerjakan juga.*speaker laptop/);
  assert.doesNotMatch(withShortcut('telfon abc', null, null), /Kerjakan juga/);
});
test('catatan cocok di tengah kalimat', () => {
  assert.match(withShortcut('nanti tolong kirim pesan ke budi aku telat', null, null), /WhatsApp/);
  assert.equal(withShortcut('jam berapa sekarang', null, null), null);
});
