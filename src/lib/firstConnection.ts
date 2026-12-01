export function splitAddress(address: string) {
  const idx = address.lastIndexOf(':');
  return idx < 0 ? { ip: address, port: 5555 } : {
    ip: address.slice(0, idx), port: Number(address.slice(idx + 1)),
  };
}

export async function firstConnection(
  address: string, saved: boolean,
  save: () => Promise<void>, connect: (address: string) => Promise<string>,
) {
  if (!saved) {
    try {
      await save();
    } catch (error) {
      // The store rejects duplicates. Only this exact backend error confirms
      // that a stale frontend list missed an existing device.
      if (error !== `Device ${address} already exists`) {
        return { kind: 'saveFailed', error } as const;
      }
    }
  }
  try {
    await connect(address);
    return { kind: 'connected' } as const;
  } catch (error) {
    return { kind: 'connectFailed', error } as const;
  }
}
