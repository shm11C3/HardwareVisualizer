import { AmbientSensorToggle } from "./AmbientSensorToggle";
import { DatabaseConversionSettings } from "./DatabaseConversionSettings";
import { DataRetentionSettings } from "./DataRetentionSettings";
import { InsightsTitle } from "./InsightsTitle";
import { InsightsToggle } from "./InsightsToggle";
import { SqliteRecoveryCopySettings } from "./SqliteRecoveryCopySettings";

export const InsightsSettings = () => {
  return (
    <div className="items-start gap-x-12 gap-y-4 p-4 xl:grid xl:grid-cols-6">
      <div className="col-span-3">
        <InsightsTitle />
        <div className="p-4">
          <InsightsToggle />
          <DataRetentionSettings />
          <AmbientSensorToggle />
          <DatabaseConversionSettings />
          <SqliteRecoveryCopySettings />
        </div>
      </div>
    </div>
  );
};
