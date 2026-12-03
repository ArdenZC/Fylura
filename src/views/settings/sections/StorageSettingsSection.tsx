import type { DeleteDestination } from "../../../types/domain";
import type { Translator } from "../../../types/ui";
import { SettingsSection, SettingsSegmentedRow } from "../components/SettingsPrimitives";

export function StorageSettingsSection({ t, deleteDestination, onDeleteDestination }: {
  t: Translator;
  deleteDestination: DeleteDestination;
  onDeleteDestination: (value: DeleteDestination) => void;
}) {
  return (
    <SettingsSection id="settings-storage" title={t("settingsNavStorage")}>
      <SettingsSegmentedRow
        id="settings-delete-destination"
        label={t("settingsDeleteDestination")}
        description={t("settingsDeleteDestinationDesc")}
        controlWidth="wide"
        value={deleteDestination}
        options={[
          { value: "fylura_trash" as const, label: t("settingsFyluraTrash") },
          { value: "system_trash" as const, label: t("settingsSystemTrash") }
        ]}
        onChange={onDeleteDestination}
      />
    </SettingsSection>
  );
}
