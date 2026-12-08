import { useState } from 'react';
import { Button } from 'react-aria-components';
import { useI18n } from '../i18n/I18nProvider';
import { platform, type Platform } from '../platform';
import { Group } from '../ui/Fields';
import { CheckIcon, CodeIcon, WarningIcon } from '../ui/icons';
import { api, errorCode, type AgentServer, type AppSettings } from './api';
import { ErrorText, ToggleRow } from './ui';
import './settings.css';

/** The name the server gets in the client. */
const SERVER_NAME = 'trama';

/**
 * One word for a POSIX shell: as it is when it holds only characters a shell never reads
 * as syntax, otherwise in single quotes, with each `'` written `'\''`.
 */
export function shellQuote(word: string): string {
  if (/^[A-Za-z0-9_@%+=:,./-]+$/.test(word)) return word;
  return `'${word.replace(/'/g, `'\\''`)}'`;
}

/**
 * One word for PowerShell or the Command Prompt on Windows: as it is when it holds only
 * characters neither reads as syntax, otherwise in double quotes, which both read the same
 * way for a path (a Windows path never holds `"`). PowerShell would still expand a `$` in
 * a folder's name; Trama's own folders have none.
 */
export function windowsQuote(word: string): string {
  if (/^[A-Za-z0-9_@+=:,./\\-]+$/.test(word)) return word;
  return `"${word}"`;
}

/**
 * The line that adds `trama-mcp` to Claude Code, with the library when the server would
 * not find it by itself (docs/development/mcp.md), quoted for the shell of `system`: a
 * POSIX shell, or on Windows PowerShell and the Command Prompt alike.
 */
export function addServerLine(
  server: AgentServer & { command: string },
  system: Platform = platform(),
): string {
  const quote = system === 'windows' ? windowsQuote : shellQuote;
  const env = server.library === null ? [] : ['-e', quote(`TRAMA_LIBRARY=${server.library}`)];
  return ['claude', 'mcp', 'add', SERVER_NAME, ...env, '--', quote(server.command)].join(' ');
}

interface Props {
  app: AppSettings;
  onApp: (app: AppSettings) => void;
  server: AgentServer;
}

/**
 * Claude (MCP): *Let agents read this library*, off by default, and the line that adds
 * `trama-mcp` to a client (ADR 0011, #285, #286).
 */
export function AgentsSection({ app, onApp, server }: Props) {
  const { t } = useI18n();
  const [pending, setPending] = useState(false);
  const [toggleError, setToggleError] = useState<string | null>(null);
  const [copied, setCopied] = useState<'copied' | 'failed' | null>(null);

  // The switch moves only once the shell answers: it never shows on while nothing answers
  // agents. On `local_api_failed` the shell has saved the setting off, as it was.
  const changeAgentsRead = async (enabled: boolean) => {
    setToggleError(null);
    setPending(true);
    try {
      await api.setAgentsReadLibrary(enabled);
      onApp({ ...app, agentsReadLibrary: enabled });
    } catch (error) {
      setToggleError(errorCode(error));
    } finally {
      setPending(false);
    }
  };

  const line =
    server.command === null ? null : addServerLine({ ...server, command: server.command });
  const copy = (text: string) => {
    setCopied(null);
    navigator.clipboard
      .writeText(text)
      .then(() => setCopied('copied'))
      .catch((error: unknown) => {
        console.error('Cannot copy the line', error);
        setCopied('failed');
      });
  };

  return (
    <>
      <Group title={t('settings-group-agents')} description={t('settings-agents-desc')}>
        <ToggleRow
          label={t('settings-agents-read')}
          description={t('settings-agents-read-desc')}
          isSelected={app.agentsReadLibrary}
          isDisabled={pending}
          onChange={(enabled) => void changeAgentsRead(enabled)}
        />
        <ErrorText code={toggleError} />
      </Group>

      <Group title={t('settings-group-agents-add')} description={t('settings-agents-add-desc')}>
        {line === null ? (
          <p className="set-warn" role="status">
            <WarningIcon aria-hidden />
            {t('settings-agents-no-server')}
          </p>
        ) : (
          <>
            <div className="set-pathbox">
              <CodeIcon aria-hidden />
              <code
                className="set-mono set-pathbox-path set-pathbox-line"
                aria-label={t('settings-agents-line')}
              >
                {line}
              </code>
              <Button className="set-btn" onPress={() => copy(line)}>
                {t('settings-agents-copy')}
              </Button>
            </div>
            <div role="status">
              {copied === 'copied' && (
                <p className="set-ok">
                  <CheckIcon aria-hidden />
                  {t('settings-agents-copied')}
                </p>
              )}
            </div>
            {copied === 'failed' && (
              <p className="set-error" role="alert">
                <WarningIcon aria-hidden />
                <span>{t('settings-agents-copy-failed')}</span>
              </p>
            )}
            {server.library !== null && (
              <p className="set-row-desc">{t('settings-agents-library-named')}</p>
            )}
          </>
        )}
      </Group>
    </>
  );
}
