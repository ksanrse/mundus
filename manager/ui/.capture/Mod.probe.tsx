import { mount, Text, View } from "nsh";
import { LayoutAnimation } from "nsh";

function Probe() {
  return (
    <View class="w-full h-full">
      <Text>{typeof LayoutAnimation}</Text>
    </View>
  );
}
mount(Probe);
