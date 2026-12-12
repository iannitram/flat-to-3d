/**
 * @file Decky Loader frontend plugin entry point for SteamOS Game Mode.
 *
 * Registers the "Flat to 3D" Quick Access Menu (QAM) drawer and triggers an immediate background
 * `3D Ready` Steam collection + `flat3d-run %command%` launch-option synchronization pass at
 * Game Mode boot so newly installed `works-now` games are ready before the user even opens the QAM.
 */
import { definePlugin } from "@decky/api";
import { staticClasses } from "@decky/ui";
import { FaVrCardboard } from "react-icons/fa";
import { Content } from "./panel";
import { syncCollection } from "./collection";
import { syncLaunchOptions } from "./launch";

export default definePlugin(() => {
  void syncCollection()
    .then((plan) => ("code" in plan ? [plan] : syncLaunchOptions(plan)))
    .catch((e) => console.error("Flat to 3D: load-time sync failed", e));
  const titleView = <div className={staticClasses.Title}>Flat to 3D</div>;

  return {
    name: "Flat to 3D",
    titleView,
    content: <Content />,
    icon: <FaVrCardboard />,
  };
});
