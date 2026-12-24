import { BackupNotice } from './backup-notice';
import { ComputerNotice } from './computer-notice';
import { DesktopUpdateToast } from './desktop-update-toast';
import { FileSavedToast } from './file-saved-toast';
import { SleepNotice } from './sleep-notice';
import { desktopRuntimeAvailable } from '../lib/desktop';

export default function DesktopToasts() {
  return (
    <div className="desktop-toasts">
      {desktopRuntimeAvailable() && <ComputerNotice />}
      {desktopRuntimeAvailable() && <SleepNotice />}
      {desktopRuntimeAvailable() && <BackupNotice />}
      <DesktopUpdateToast />
      <FileSavedToast />
    </div>
  );
}
