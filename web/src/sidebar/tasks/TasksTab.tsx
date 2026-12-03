import { TaskFeed } from "../../views/agents/TaskViews";
import type { SidebarTab } from "../registry";

export const tasksTab: SidebarTab = {
  id: "tasks",
  title: "Tasks",
  icon: "☷",
  key: "F5",
  order: 5,
  component: () => <TaskFeed sidebar />,
};
