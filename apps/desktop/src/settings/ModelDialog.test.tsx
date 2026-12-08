import { clearMocks, mockIPC } from '@tauri-apps/api/mocks';
import { render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, describe, expect, it, vi } from 'vitest';
import { I18nProvider } from '../i18n/I18nProvider';
import type { ModelSettings, ProviderModel } from './api';
import { ModelDialog } from './ProviderDialogs';

const PROVIDER = '0190b1c2-0000-7000-8000-000000000009';

function model(reasoningEffort: string | null): ProviderModel {
  return {
    modelId: 'thinker',
    listed: true,
    catalogContextTokens: 131_072,
    catalogMaxOutputTokens: null,
    contextTokensOverride: null,
    maxOutputTokensOverride: null,
    inputPriceMicros: null,
    outputPriceMicros: null,
    reasoningEffort,
    calibrated: false,
    recommendedFor: [],
  };
}

/** Opens the dialog of `existing`; the core saves what it is sent unless it `refuses`. */
function open(existing: ProviderModel | 'new', refuses?: string) {
  const sent: ModelSettings[] = [];
  mockIPC((cmd, args) => {
    if (cmd !== 'set_model_settings') throw new Error(`unexpected command ${cmd}`);
    const { input } = args as { input: ModelSettings };
    sent.push(input);
    if (refuses) throw refuses;
    return { ...model(input.reasoningEffort), modelId: input.modelId };
  });
  const onSaved = vi.fn();
  render(
    <I18nProvider locale="en">
      <ModelDialog
        providerId={PROVIDER}
        model={existing}
        currency="EUR"
        onClose={vi.fn()}
        onSaved={onSaved}
      />
    </I18nProvider>,
  );
  return { sent, onSaved, user: userEvent.setup() };
}

afterEach(() => clearMocks());

describe('ModelDialog: how much the model reasons', () => {
  it('sends the word the user wrote, without the spaces around it', async () => {
    const { sent, onSaved, user } = open(model(null));
    const reasoning = screen.getByRole('textbox', { name: 'Reasoning' });
    expect(reasoning).toHaveValue('');
    expect(screen.getByText(/in the word its provider uses/)).toBeInTheDocument();

    await user.type(reasoning, ' low ');
    await user.click(screen.getByRole('button', { name: 'Save' }));
    await waitFor(() => expect(onSaved).toHaveBeenCalledTimes(1));
    expect(sent).toEqual([
      {
        providerId: PROVIDER,
        modelId: 'thinker',
        contextTokens: null,
        maxOutputTokens: null,
        inputPriceMicros: null,
        outputPriceMicros: null,
        reasoningEffort: 'low',
      },
    ]);
    expect(onSaved).toHaveBeenCalledWith(expect.objectContaining({ reasoningEffort: 'low' }));
  });

  it('shows the word a model has, and sends none when it is cleared: the model decides', async () => {
    const { sent, user } = open(model('high'));
    const reasoning = screen.getByRole('textbox', { name: 'Reasoning' });
    expect(reasoning).toHaveValue('high');

    await user.clear(reasoning);
    await user.click(screen.getByRole('button', { name: 'Save' }));
    await waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0]?.reasoningEffort).toBeNull();
  });

  it('sets it for a model added by hand too', async () => {
    const { sent, user } = open('new');
    await user.type(screen.getByRole('textbox', { name: 'Model id' }), 'custom');
    await user.type(screen.getByRole('textbox', { name: 'Reasoning' }), 'off');
    await user.click(screen.getByRole('button', { name: 'Save' }));
    await waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0]).toMatchObject({ modelId: 'custom', reasoningEffort: 'off' });
  });

  it('says so when the core refuses what was written, and stays open', async () => {
    const { onSaved, user } = open(model(null), 'invalid_setting');
    await user.type(screen.getByRole('textbox', { name: 'Reasoning' }), 'very high');
    await user.click(screen.getByRole('button', { name: 'Save' }));
    expect(await screen.findByRole('alert')).toHaveTextContent("This value can't be saved.");
    expect(onSaved).not.toHaveBeenCalled();
  });

  it('names the field in Italian', () => {
    mockIPC(() => undefined);
    render(
      <I18nProvider locale="it">
        <ModelDialog
          providerId={PROVIDER}
          model={model(null)}
          currency="EUR"
          onClose={vi.fn()}
          onSaved={vi.fn()}
        />
      </I18nProvider>,
    );
    expect(screen.getByRole('textbox', { name: 'Ragionamento' })).toBeInTheDocument();
  });
});
