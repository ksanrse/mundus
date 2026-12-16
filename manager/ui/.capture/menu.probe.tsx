import { mount, View } from "nsh";
import { Window } from "nsh/desktop";
import { cobaltFoundry } from "../nsh-ui";
import { BurgerButton, burgerOpen, WindowMenu } from "../windowMenu";

function Probe() {
  Window.setFrame({ origin: { x: -20000, y: -20000 } });
  return (
    <View class="w-full h-full" style={{ backgroundColor: cobaltFoundry.shell }}>
      <View class="flex-row items-center" style={{ height: 48, paddingLeft: 16 }}>
        <BurgerButton colors={cobaltFoundry} />
      </View>
      {burgerOpen() ? (
        <WindowMenu colors={cobaltFoundry} onCommand={() => {}} />
      ) : null}
    </View>
  );
}

mount(Probe);
