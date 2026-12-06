// Independent verification overlay for issue #13438 / PR #13484 (test-only; not part of the PR).
// The same file runs unchanged against the pre-fix merge-base and the PR head.
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { IntlTestWrapper } from '../../i18n/test-utils';
import AgentLoopSettings from './AgentLoopSettings';

// Mock config layers: writes go to the user layer, which overrides a lower (admin) layer.
const userLayer: Record<string, unknown> = {};
const lowerLayer: Record<string, unknown> = {};
const gates: (() => void)[] = [];
let holdNextUpsert = false;

const read = vi.fn(async (key: string) =>
  key in userLayer ? userLayer[key] : key in lowerLayer ? lowerLayer[key] : null
);
const upsert = vi.fn(async (key: string, value: unknown) => {
  if (holdNextUpsert) {
    holdNextUpsert = false;
    await new Promise<void>((resolve) => gates.push(resolve));
  }
  userLayer[key] = value;
});
const remove = vi.fn(async (key: string) => {
  delete userLayer[key];
});

vi.mock('../ConfigContext', () => ({
  useConfig: () => ({ read, upsert, remove }),
}));

type Spec = {
  label: string;
  key: string;
  min: number;
  max: number;
  toConfig: (shown: number) => number;
  defaultShown: number | null;
  userShown: number;
  lowerShown: number;
};

const same = (n: number) => n;
const specs: Spec[] = [
  {
    label: 'Turns',
    key: 'GOOSE_MAX_TURNS',
    min: 1,
    max: 10000,
    toConfig: same,
    defaultShown: 1000,
    userShown: 40,
    lowerShown: 250,
  },
  {
    label: 'Threshold %',
    key: 'GOOSE_AUTO_COMPACT_THRESHOLD',
    min: 1,
    max: 99,
    toConfig: (n) => n / 100,
    defaultShown: 80,
    userShown: 60,
    lowerShown: 90,
  },
  {
    label: 'Token limit',
    key: 'GOOSE_AUTO_COMPACT_TOKEN_LIMIT',
    min: 1000,
    max: 10000000,
    toConfig: same,
    defaultShown: 225000,
    userShown: 300000,
    lowerShown: 750000,
  },
  {
    label: 'Cutoff',
    key: 'GOOSE_TOOL_CALL_CUTOFF',
    min: 1,
    max: 100000,
    toConfig: same,
    defaultShown: null,
    userShown: 15,
    lowerShown: 45,
  },
  {
    label: 'Retry timeout',
    key: 'GOOSE_RECIPE_RETRY_TIMEOUT_SECONDS',
    min: 1,
    max: 3600,
    toConfig: same,
    defaultShown: 300,
    userShown: 90,
    lowerShown: 1200,
  },
  {
    label: 'Failure timeout',
    key: 'GOOSE_RECIPE_ON_FAILURE_TIMEOUT_SECONDS',
    min: 1,
    max: 3600,
    toConfig: same,
    defaultShown: 600,
    userShown: 90,
    lowerShown: 1200,
  },
  {
    label: 'Block limit',
    key: 'GOOSE_STOP_HOOK_BLOCK_CAP',
    min: 1,
    max: 100,
    toConfig: same,
    defaultShown: 8,
    userShown: 5,
    lowerShown: 20,
  },
];

const field = (label: string) => screen.getByLabelText(label) as HTMLInputElement;

async function renderLoaded(label: string) {
  render(
    <IntlTestWrapper>
      <AgentLoopSettings />
    </IntlTestWrapper>
  );
  await waitFor(() => expect(screen.getByLabelText('Enable Slash commands')).not.toBeChecked());
  await waitFor(() => expect(field(label)).not.toBeDisabled());
}

const settle = () => new Promise((resolve) => setTimeout(resolve, 20));

beforeEach(() => {
  vi.clearAllMocks();
  holdNextUpsert = false;
  for (const k of Object.keys(userLayer)) delete userLayer[k];
  for (const k of Object.keys(lowerLayer)) delete lowerLayer[k];
  userLayer.GOOSE_SLASH_COMMANDS_ENABLED = false;
  userLayer.GOOSE_TOOL_PAIR_SUMMARIZATION = true;
});

afterEach(async () => {
  for (const release of gates.splice(0)) release();
  await settle();
});

describe.each(specs)('verify $label', (s) => {
  it.each(['default', 'lower', 'user'] as const)(
    'unchanged blur writes nothing (value from %s layer)',
    async (source) => {
      if (source === 'lower') lowerLayer[s.key] = s.toConfig(s.lowerShown);
      if (source === 'user') userLayer[s.key] = s.toConfig(s.userShown);
      const before = { ...userLayer };
      const shown =
        source === 'default' ? s.defaultShown : source === 'lower' ? s.lowerShown : s.userShown;
      const user = userEvent.setup();
      await renderLoaded(s.label);
      await waitFor(() => expect(field(s.label)).toHaveValue(shown));

      await user.click(field(s.label));
      await user.tab();
      await settle();

      expect(upsert).not.toHaveBeenCalled();
      expect(remove).not.toHaveBeenCalled();
      expect(userLayer).toEqual(before);
    }
  );

  it('clear removes the user override and shows the lower-layer value', async () => {
    lowerLayer[s.key] = s.toConfig(s.lowerShown);
    userLayer[s.key] = s.toConfig(s.userShown);
    const user = userEvent.setup();
    await renderLoaded(s.label);
    await waitFor(() => expect(field(s.label)).toHaveValue(s.userShown));

    await user.clear(field(s.label));
    await user.tab();

    await waitFor(() => expect(field(s.label)).toHaveValue(s.lowerShown));
    expect(remove).toHaveBeenCalledWith(s.key, false);
    expect(upsert).not.toHaveBeenCalled();
    expect(userLayer).not.toHaveProperty(s.key);
  });

  it('clear with no lower layer shows the built-in default', async () => {
    userLayer[s.key] = s.toConfig(s.userShown);
    const user = userEvent.setup();
    await renderLoaded(s.label);
    await waitFor(() => expect(field(s.label)).toHaveValue(s.userShown));

    await user.clear(field(s.label));
    await user.tab();

    await waitFor(() => expect(field(s.label)).toHaveValue(s.defaultShown));
    expect(upsert).not.toHaveBeenCalled();
    expect(userLayer).not.toHaveProperty(s.key);
  });

  it.each([
    ['above the maximum', (sp: Spec) => sp.max * 10],
    ['below the minimum', (sp: Spec) => sp.min - 1],
  ] as const)('out-of-range input %s is never saved as typed', async (_case, raw) => {
    const user = userEvent.setup();
    await renderLoaded(s.label);

    await user.clear(field(s.label));
    await user.type(field(s.label), String(raw(s)));
    await user.tab();
    await settle();

    expect(userLayer[s.key]).not.toBe(s.toConfig(raw(s)));
    for (const [, value] of upsert.mock.calls) {
      expect(value).toBeGreaterThanOrEqual(s.toConfig(s.min));
      expect(value).toBeLessThanOrEqual(s.toConfig(s.max));
    }
  });

  it('out-of-range input that clamps to the stored value writes nothing', async () => {
    userLayer[s.key] = s.toConfig(s.max);
    const user = userEvent.setup();
    await renderLoaded(s.label);
    await waitFor(() => expect(field(s.label)).toHaveValue(s.max));

    await user.clear(field(s.label));
    await user.type(field(s.label), String(s.max * 10));
    await user.tab();
    await settle();

    expect(field(s.label)).toHaveValue(s.max);
    expect(upsert).not.toHaveBeenCalled();
    expect(userLayer[s.key]).toBe(s.toConfig(s.max));
  });

  it('invalid (non-numeric) input saves no value', async () => {
    const user = userEvent.setup();
    await renderLoaded(s.label);

    await user.clear(field(s.label));
    await user.type(field(s.label), 'abc');
    await user.tab();
    await settle();

    expect(upsert).not.toHaveBeenCalled();
    expect(userLayer).not.toHaveProperty(s.key);
  });

  it('rapid edits persist the latest value when the first save completes last', async () => {
    const user = userEvent.setup();
    await renderLoaded(s.label);

    holdNextUpsert = true;
    await user.clear(field(s.label));
    await user.type(field(s.label), String(s.userShown));
    await user.tab();
    await user.clear(field(s.label));
    await user.type(field(s.label), String(s.lowerShown));
    await user.tab();
    await settle();
    for (const release of gates.splice(0)) release();
    await settle();

    await waitFor(() => expect(userLayer[s.key]).toBe(s.toConfig(s.lowerShown)));
    await settle();
    expect(userLayer[s.key]).toBe(s.toConfig(s.lowerShown));
    expect(field(s.label)).toHaveValue(s.lowerShown);
  });

  it('rapid edit back to the original value persists the original', async () => {
    userLayer[s.key] = s.toConfig(s.userShown);
    const user = userEvent.setup();
    await renderLoaded(s.label);
    await waitFor(() => expect(field(s.label)).toHaveValue(s.userShown));

    holdNextUpsert = true;
    await user.clear(field(s.label));
    await user.type(field(s.label), String(s.lowerShown));
    await user.tab();
    await user.clear(field(s.label));
    await user.type(field(s.label), String(s.userShown));
    await user.tab();
    await settle();
    for (const release of gates.splice(0)) release();
    await settle();

    await waitFor(() => expect(userLayer[s.key]).toBe(s.toConfig(s.userShown)));
    await settle();
    expect(userLayer[s.key]).toBe(s.toConfig(s.userShown));
  });
});

describe('verify disabled compaction (threshold 0) control', () => {
  it.each(['lower', 'user'] as const)(
    'threshold 0 from the %s layer survives an unchanged blur',
    async (source) => {
      (source === 'lower' ? lowerLayer : userLayer).GOOSE_AUTO_COMPACT_THRESHOLD = 0;
      const before = { ...userLayer };
      const user = userEvent.setup();
      await renderLoaded('Threshold %');
      await waitFor(() => expect(field('Threshold %')).toHaveValue(0));

      await user.click(field('Threshold %'));
      await user.tab();
      await settle();

      expect(upsert).not.toHaveBeenCalled();
      expect(remove).not.toHaveBeenCalled();
      expect(userLayer).toEqual(before);
      expect(field('Threshold %')).toHaveValue(0);
    }
  );
});
