import { addDevice, connectDevice, getDevices } from './api';
import { getErrorMessage } from './errors';
import { firstConnection } from './firstConnection';
import { t } from './i18n';
import { store } from './stores.svelte';

export async function addAndConnect(name: string, ip: string, port: number) {
  const saved = store.devices.some((d) => d.ip_address === ip && d.port === port);
  const result = await firstConnection(`${ip}:${port}`, saved,
    () => addDevice(name, ip, port), connectDevice);

  if (result.kind !== 'saveFailed') {
    try {
      store.devices = await getDevices();
    } catch {
      // List synchronization does not change the outcome of either command.
    }
  }
  const message = result.kind === 'connected' ? t('addDevice.connectedDirect') :
    [t(result.kind === 'saveFailed' ? 'addDevice.saveFailed' : 'addDevice.savedConnectFailed'),
      getErrorMessage(result.error, '')].filter(Boolean).join(': ');
  return { kind: result.kind, message };
}
