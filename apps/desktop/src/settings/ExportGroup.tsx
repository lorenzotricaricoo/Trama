import { listen } from '@tauri-apps/api/event';
import { useEffect, useState } from 'react';
import { Button, ProgressBar } from 'react-aria-components';
import {
  cancelExport,
  EXPORT_EVENT,
  exportLibrary,
  revealExport,
  type ExportProgress,
  type LibraryExport,
} from '../export/api';
import { useSpeakerLabels } from '../export/useSaveMarkdown';
import { useI18n } from '../i18n/I18nProvider';
import { InfoIcon } from '../ui/icons';
import { Group, Row } from '../ui/Fields';
import { errorCode } from './api';
import { ErrorText } from './ui';
import './settings.css';
import '../ui/controls.css';

/**
 * *Export the library…* (#388), in Settings › Data and privacy: what an export holds and
 * leaves out, its progress with *Cancel*, then where it went with *Show in folder*. The
 * shell asks for the folder and writes the files; an export that fails or is cancelled
 * leaves nothing behind.
 */
export function ExportGroup() {
  const { t } = useI18n();
  const labels = useSpeakerLabels();
  const [running, setRunning] = useState(false);
  const [progress, setProgress] = useState<ExportProgress | null>(null);
  const [done, setDone] = useState<LibraryExport | null>(null);
  const [cancelled, setCancelled] = useState(false);
  const [error, setError] = useState<string | null>(null);

  // The progress the shell tells while an export runs.
  useEffect(() => {
    if (!running) return;
    const unlisten = listen<ExportProgress>(EXPORT_EVENT, (event) => setProgress(event.payload));
    return () => void unlisten.then((stop) => stop());
  }, [running]);

  const start = async () => {
    setError(null);
    setDone(null);
    setCancelled(false);
    setProgress(null);
    setRunning(true);
    try {
      const result = await exportLibrary(t('settings-export-dialog-title'), labels);
      setDone(result);
    } catch (err) {
      const code = errorCode(err);
      if (code === 'cancelled') setCancelled(true);
      else setError(code);
    } finally {
      setRunning(false);
    }
  };

  const reveal = async () => {
    setError(null);
    try {
      await revealExport();
    } catch (err) {
      setError(errorCode(err));
    }
  };

  const percent = progress && progress.total > 0 ? (progress.done / progress.total) * 100 : 0;

  return (
    <Group title={t('settings-group-export')} description={t('settings-export-desc')}>
      <Row description={t('settings-export-leaves-out')}>
        {running ? (
          <Button className="set-btn" onPress={() => void cancelExport()}>
            {t('settings-export-cancel')}
          </Button>
        ) : (
          <Button className="set-btn" onPress={() => void start()}>
            {t('settings-export-now')}
          </Button>
        )}
      </Row>
      {running && progress && (
        <ProgressBar aria-label={t('settings-export-progress-label')} value={percent}>
          <span className="set-row-desc">
            {t('settings-export-progress', { done: progress.done, total: progress.total })}
          </span>
        </ProgressBar>
      )}
      {done && (
        <div className="set-callout" role="status">
          <InfoIcon aria-hidden />
          <div>
            <p>
              {t('settings-export-done', {
                name: done.folderName,
                meetings: done.counts.meetings,
                notes: done.counts.notes,
                documents: done.counts.documents,
                projects: done.counts.projects,
                people: done.counts.people,
              })}
            </p>
            <p className="set-mono set-path" title={done.path}>
              {done.path}
            </p>
            <Button className="set-link" onPress={() => void reveal()}>
              {t('settings-export-reveal')}
            </Button>
          </div>
        </div>
      )}
      {cancelled && (
        <p className="set-row-desc" role="status">
          {t('settings-export-cancelled')}
        </p>
      )}
      <ErrorText code={error} />
    </Group>
  );
}
