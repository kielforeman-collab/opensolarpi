// Phase 4 #28: simulated homestead sensors must never be presented as live.
import test from 'node:test';
import assert from 'node:assert/strict';
import {
  isSimulatedSensorSource,
  sensorSourceBadge,
  sensorSourceKind
} from './.compiled/homestead.js';

test('sensor sources classify the same way as the Rust backend', () => {
  assert.equal(sensorSourceKind('live:esphome-ultrasonic'), 'live');
  assert.equal(sensorSourceKind('live:esphome-tank'), 'live');
  assert.equal(sensorSourceKind('live:1-wire (/sys/bus/w1/devices/28-0001/w1_slave)'), 'live');
  assert.equal(sensorSourceKind('live:esphome-barometer'), 'live');
  assert.equal(sensorSourceKind('manual-override'), 'manual');
  assert.equal(sensorSourceKind('simulated-homestead'), 'simulated');
  assert.equal(sensorSourceKind('simulated-ds18b20'), 'simulated');
  assert.equal(sensorSourceKind('offline-estimate'), 'simulated');
  assert.equal(sensorSourceKind('1-wire-read-error'), 'unavailable');
  assert.equal(sensorSourceKind(''), 'unavailable');
  assert.equal(sensorSourceKind(null), 'unavailable');

  assert.equal(sensorSourceBadge('live:esphome-tank'), 'LIVE');
  assert.equal(sensorSourceBadge('manual-override'), 'MANUAL');
  assert.equal(sensorSourceBadge('simulated-homestead'), 'SIMULATED');
  assert.equal(sensorSourceBadge('offline-estimate'), 'SIMULATED');
  assert.equal(sensorSourceBadge('1-wire-read-error'), 'NO SENSOR');

  assert.equal(isSimulatedSensorSource('simulated-homestead'), true);
  assert.equal(isSimulatedSensorSource('offline-estimate'), true);
  assert.equal(isSimulatedSensorSource('live:esphome-tank'), false);
  assert.equal(isSimulatedSensorSource('manual-override'), false);
  assert.equal(isSimulatedSensorSource('1-wire-read-error'), false);
});
