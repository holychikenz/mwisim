// Hands Rust the game data its optimiser reads (rust/src/optimizer), once: import it, after initWasm(), before the first call to a tool.
import { ensureCatalog, loadData } from "../../../shared/wasm.js";
import combatTriggerComparatorDetailMap from "../../../src/combatsimulator/data/combatTriggerComparatorDetailMap.json";
import combatTriggerConditionDetailMap from "../../../src/combatsimulator/data/combatTriggerConditionDetailMap.json";
import levelExperienceTable from "../../../src/combatsimulator/data/levelExperienceTable.json";
import gameData from "./gameData.js";

const { abilityDetailMap, abilitySlotsLevelRequirementList, actionDetailMap, combatMonsterDetailMap, combatTriggerDependencyDetailMap, enhancementLevelTotalBonusMultiplierTable, itemDetailMap, labyrinthCrateDetailMap } = gameData;
ensureCatalog({
    abilityDetailMap, abilitySlotsLevelRequirementList, actionDetailMap, combatMonsterDetailMap, combatTriggerComparatorDetailMap, combatTriggerConditionDetailMap, combatTriggerDependencyDetailMap,
    enhancementLevelTotalBonusMultiplierTable, itemDetailMap, labyrinthCrateDetailMap, levelExperienceTable,
});
loadData(gameData); // trigger bounds and labyrinth experience build the players and monsters
