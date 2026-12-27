import { mount, signal, Text, View } from "nsh";
import { Sidebar } from "@/sidebar";
import { UpdateNotice } from "@/updateNotice";
import { updateNoticeVisible } from "@/updateModel";
import { demoState } from "@/state";
import type { ManagerState } from "@/state";
import { cobaltFoundry } from "@/nsh-ui";
import { navigation } from "@/navigation";

const state = signal<ManagerState>(demoState);

function Probe() {
  return (
    <View class="relative h-full w-full flex-row" style={{ backgroundColor: cobaltFoundry.shell }}>
      <Sidebar
        colors={cobaltFoundry}
        groups={navigation}
        current="server"
        topInset={40}
        onNavigate={() => {}}
      />
      <View class="flex-1 flex-col" style={{ gap: 8, padding: 16 }}>
        <Text>{`direct: ${state().updates.state} ${state().updates.percent}`}</Text>
        <View
          role="button"
          accessibilityLabel="probe-downloading"
          onPress={() =>
            state.set({
              ...state(),
              updates: { ...state().updates, state: "downloading", percent: 42 },
            })
          }
        >
          <Text>probe-downloading</Text>
        </View>
        <View
          role="button"
          accessibilityLabel="probe-downloaded"
          onPress={() =>
            state.set({
              ...state(),
              updates: {
                ...state().updates,
                state: "downloaded",
                canInstall: true,
                percent: 100,
              },
            })
          }
        >
          <Text>probe-downloaded</Text>
        </View>
      </View>
      {updateNoticeVisible(state().updates) ? (
        <UpdateNotice colors={cobaltFoundry} updates={() => state().updates} onCommand={() => {}} />
      ) : null}
    </View>
  );
}

mount(Probe);
