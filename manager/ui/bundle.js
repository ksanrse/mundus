import * as rt from "nsh:rt";
import { append, bindProp, component, element, insert, prop, setup, spread, text } from "nsh:rt";
import { effect, mount, nativeComponent, signal } from "nsh";
import { currentWindow, titleBar } from "nsh/desktop";
import { platform } from "os";

//#region \0nsh-app
(0, rt.target)?.("0.9.0");
setup(null, "{\n  \"cssVars\": {\n    \"theme\": {\n      \"font-sans\": \"Inter\",\n      \"font-size-body\": \"13px\",\n      \"font-size-label\": \"12px\"\n    }\n  }\n}\n", null, null, "{\"id\":\"computer.mundus.app\",\"name\":\"Mundus\",\"version\":\"0.1.0\",\"build\":1,\"development\":true}");

//#endregion
//#region nsh-ui/types.ts
/** Metrics of the settings shell the Manager and NSH preference panes wear. */
const settingsMetrics = {
	sidebarWidth: 240,
	sidebarPadding: 8,
	sidebarTop: 16,
	searchHeight: 32,
	searchGap: 8,
	navRowHeight: 40,
	navGroupGap: 14,
	navEntryGap: 2,
	tileSize: 24,
	tileRadius: 6,
	logoRowHeight: 50,
	logoRowPadding: 7,
	logoTileSize: 36,
	cardRadius: 10,
	cardRowHeight: 51,
	cardDenseRowHeight: 50,
	cardPaddingX: 10,
	cardPaddingY: 8,
	cardDensePaddingY: 6,
	fieldRowHeight: 48,
	fieldLabelWidth: 62,
	pageGutter: 16,
	pageMaxWidth: 1180,
	pageTop: 12,
	pageBottom: 56,
	headerHeight: 26,
	headerGap: 18,
	sectionGap: 40,
	labelGap: 8
};

//#endregion
//#region nsh-ui/icons.ts
const icons = {
	mundus: "data:image/svg+xml,%3Csvg%20xmlns%3D%22http%3A%2F%2Fwww.w3.org%2F2000%2Fsvg%22%20viewBox%3D%220%200%20854%20841%22%20fill%3D%22none%22%3E%3Cpath%20d%3D%22M848.85895%20312.15771C833.823%20246.3922%20789.67505%20200.34573%20750.2724%20209.29922C719.13416%20216.38741%20414.19922%20453.55243%20336.24701%20504.18228C403.00226%20439.42935%20679.25177%20166.39703%20693.11469%20137.61795C710.65662%20101.21774%20675.57306%2047.923195%20614.73621%2018.664467C553.89935%20-10.594261%20490.39661%20-4.8384075%20472.80139%2031.615091C458.93848%2060.394169%20320.19763%20399.6716%20311.18674%20492.19101C302.17584%20399.6716%20394.95541%2060.447464%20381.0925%2031.615091C363.5506%20-4.8384075%20299.99451%20-10.594261%20239.15767%2018.664467C178.32083%2047.923195%20143.23724%20101.21774%20160.77916%20137.61795C174.64207%20166.39703%20219.37186%20439.48267%20286.12711%20504.18228C208.12158%20453.55243%20134.75906%20216.38741%20103.62083%20209.29922C64.164856%20200.29243%2020.016878%20246.3389%205.0342722%20312.15771C-10.001652%20377.92322%209.7798576%20438.57248%2049.235832%20447.57925C80.374062%20454.66742%20187.75366%20543.08728%20279.99533%20531.3092C191.75259%20560.6745%2094.663284%20517.02222%2069.656731%20536.95441C38.038635%20562.16272%2046.516647%20625.37006%2088.638565%20678.13171C130.70715%20730.89337%20190.47778%20753.22388%20222.09589%20728.01556C247.10245%20708.08337%20249.01703%20632.46222%20297.32394%20553C265.2793%20640.29651%20304.74017%20735.79651%20304.74017%20767.77325C304.74017%20808.22388%20359.44498%20841%20427%20841C494.55502%20841%20549.2605%20808.22388%20549.2605%20767.77325C549.2605%20735.84979%20357.2009%20640.29651%20325.15625%20553C373.46317%20632.46222%20606.89819%20708.08337%20631.90472%20728.01556C663.52283%20753.22388%20723.29346%20730.89337%20765.36206%20678.13171C807.43066%20625.37006%20815.96136%20562.16272%20784.34326%20536.95441C759.33673%20517.02222%20430.72763%20560.6745%20342.48489%20531.3092C434.72656%20543.08728%20773.57263%20454.66742%20804.76416%20447.57925C844.22015%20438.57248%20864.00165%20377.97653%20848.9657%20312.15771L848.85895%20312.15771Z%22%20fill%3D%22currentColor%22%20fill-rule%3D%22nonzero%22%2F%3E%3C%2Fsvg%3E",
	about: "data:image/svg+xml,%3Csvg%20xmlns%3D%22http%3A%2F%2Fwww.w3.org%2F2000%2Fsvg%22%20viewBox%3D%220%200%2024%2024%22%20fill%3D%22none%22%3E%3Cpath%20d%3D%22M16%202V6M8%202V6%22%20stroke%3D%22currentColor%22%20stroke-linecap%3D%22round%22%20stroke-linejoin%3D%22round%22%20stroke-width%3D%221.5%22%2F%3E%3Cpath%20d%3D%22M13%204H11C7.22876%204%205.34315%204%204.17157%205.17157C3%206.34315%203%208.22876%203%2012V14C3%2017.7712%203%2019.6569%204.17157%2020.8284C5.34315%2022%207.22876%2022%2011%2022H13C16.7712%2022%2018.6569%2022%2019.8284%2020.8284C21%2019.6569%2021%2017.7712%2021%2014V12C21%208.22876%2021%206.34315%2019.8284%205.17157C18.6569%204%2016.7712%204%2013%204Z%22%20stroke%3D%22currentColor%22%20stroke-linecap%3D%22round%22%20stroke-linejoin%3D%22round%22%20stroke-width%3D%221.5%22%2F%3E%3Cpath%20d%3D%22M3%2010H21%22%20stroke%3D%22currentColor%22%20stroke-linecap%3D%22round%22%20stroke-linejoin%3D%22round%22%20stroke-width%3D%221.5%22%2F%3E%3Cpath%20d%3D%22M10%2018.5002L9.99999%2013.8474C9.99999%2013.6557%209.86325%2013.5002%209.69458%2013.5002H9M14%2018.4983L15.4855%2013.8923C15.4951%2013.8626%2015.5%2013.8315%2015.5%2013.8002C15.5%2013.6346%2015.3657%2013.5002%2015.2%2013.5002L13%2013.5%22%20stroke%3D%22currentColor%22%20stroke-linecap%3D%22round%22%20stroke-linejoin%3D%22round%22%20stroke-width%3D%221.5%22%2F%3E%3C%2Fsvg%3E",
	check: "data:image/svg+xml,%3Csvg%20xmlns%3D%22http%3A%2F%2Fwww.w3.org%2F2000%2Fsvg%22%20viewBox%3D%220%200%2024%2024%22%20fill%3D%22none%22%3E%3Cpath%20d%3D%22M5%2013.2592L7.58583%2015.9568C8.2525%2016.6523%208.58583%2017%209.00004%2017C9.41425%2017%209.74759%2016.6523%2010.4143%2015.9568L19%207%22%20stroke%3D%22currentColor%22%20stroke-linecap%3D%22round%22%20stroke-linejoin%3D%22round%22%20stroke-width%3D%221.5%22%2F%3E%3C%2Fsvg%3E",
	inbox: "data:image/svg+xml,%3Csvg%20xmlns%3D%22http%3A%2F%2Fwww.w3.org%2F2000%2Fsvg%22%20viewBox%3D%220%200%2024%2024%22%20fill%3D%22none%22%3E%3Cpath%20d%3D%22M2.5%2012C2.5%207.52166%202.5%205.28249%203.89124%203.89124C5.28249%202.5%207.52166%202.5%2012%202.5C16.4783%202.5%2018.7175%202.5%2020.1088%203.89124C21.5%205.28249%2021.5%207.52166%2021.5%2012C21.5%2016.4783%2021.5%2018.7175%2020.1088%2020.1088C18.7175%2021.5%2016.4783%2021.5%2012%2021.5C7.52166%2021.5%205.28249%2021.5%203.89124%2020.1088C2.5%2018.7175%202.5%2016.4783%202.5%2012Z%22%20stroke%3D%22currentColor%22%20stroke-linecap%3D%22round%22%20stroke-linejoin%3D%22round%22%20stroke-width%3D%221.5%22%2F%3E%3Cpath%20d%3D%22M21.5%2013.5H16.5743C15.7322%2013.5%2015.0706%2014.2036%2014.6995%2014.9472C14.2963%2015.7551%2013.4889%2016.5%2012%2016.5C10.5111%2016.5%209.70373%2015.7551%209.30054%2014.9472C8.92942%2014.2036%208.26777%2013.5%207.42566%2013.5H2.5%22%20stroke%3D%22currentColor%22%20stroke-linejoin%3D%22round%22%20stroke-width%3D%221.5%22%2F%3E%3C%2Fsvg%3E",
	logbook: "data:image/svg+xml,%3Csvg%20xmlns%3D%22http%3A%2F%2Fwww.w3.org%2F2000%2Fsvg%22%20viewBox%3D%220%200%2024%2024%22%20fill%3D%22none%22%3E%3Cpath%20d%3D%22M7.99978%203.5H6.60021C4.43183%203.5%203.34764%203.5%202.67399%204.17362C2.00034%204.84724%202.00029%205.93144%202.00021%208.09982L2%2013.3998C1.99992%2015.5684%201.99987%2016.6526%202.67353%2017.3263C3.34719%2018%204.43146%2018%206.6%2018H8.95042C10.4329%2018%2011.7092%2019.0464%2011.9999%2020.5V5.5C11.0556%204.24097%209.99989%203.5%207.99978%203.5Z%22%20stroke%3D%22currentColor%22%20stroke-linecap%3D%22round%22%20stroke-linejoin%3D%22round%22%20stroke-width%3D%221.5%22%2F%3E%3Cpath%20d%3D%22M16.0001%203.5H17.3997C19.5681%203.5%2020.6523%203.5%2021.3259%204.17362C21.9996%204.84724%2021.9996%205.93144%2021.9997%208.09982L21.9999%2013.3998C22%2015.5684%2022%2016.6526%2021.3264%2017.3263C20.6527%2018%2019.5684%2018%2017.3999%2018H15.0495C13.567%2018%2012.2907%2019.0464%2012%2020.5V5.5C12.9443%204.24097%2014%203.5%2016.0001%203.5Z%22%20stroke%3D%22currentColor%22%20stroke-linecap%3D%22round%22%20stroke-linejoin%3D%22round%22%20stroke-width%3D%221.5%22%2F%3E%3C%2Fsvg%3E",
	more: "data:image/svg+xml,%3Csvg%20xmlns%3D%22http%3A%2F%2Fwww.w3.org%2F2000%2Fsvg%22%20viewBox%3D%220%200%2024%2024%22%20fill%3D%22none%22%3E%3Cpath%20d%3D%22M21%2012C21%2011.1716%2020.3284%2010.5%2019.5%2010.5C18.6716%2010.5%2018%2011.1716%2018%2012C18%2012.8284%2018.6716%2013.5%2019.5%2013.5C20.3284%2013.5%2021%2012.8284%2021%2012Z%22%20stroke%3D%22currentColor%22%20stroke-width%3D%221.5%22%2F%3E%3Cpath%20d%3D%22M13.5%2012C13.5%2011.1716%2012.8284%2010.5%2012%2010.5C11.1716%2010.5%2010.5%2011.1716%2010.5%2012C10.5%2012.8284%2011.1716%2013.5%2012%2013.5C12.8284%2013.5%2013.5%2012.8284%2013.5%2012Z%22%20stroke%3D%22currentColor%22%20stroke-width%3D%221.5%22%2F%3E%3Cpath%20d%3D%22M6%2012C6%2011.1716%205.32843%2010.5%204.5%2010.5C3.67157%2010.5%203%2011.1716%203%2012C3%2012.8284%203.67157%2013.5%204.5%2013.5C5.32843%2013.5%206%2012.8284%206%2012Z%22%20stroke%3D%22currentColor%22%20stroke-width%3D%221.5%22%2F%3E%3C%2Fsvg%3E",
	nextWeek: "data:image/svg+xml,%3Csvg%20xmlns%3D%22http%3A%2F%2Fwww.w3.org%2F2000%2Fsvg%22%20viewBox%3D%220%200%2024%2024%22%20fill%3D%22none%22%3E%3Cpath%20d%3D%22M16%202V6M8%202V6%22%20stroke%3D%22currentColor%22%20stroke-linecap%3D%22round%22%20stroke-linejoin%3D%22round%22%20stroke-width%3D%221.5%22%2F%3E%3Cpath%20d%3D%22M13%204H11C7.22876%204%205.34315%204%204.17157%205.17157C3%206.34315%203%208.22876%203%2012V14C3%2017.7712%203%2019.6569%204.17157%2020.8284C5.34315%2022%207.22876%2022%2011%2022H13C16.7712%2022%2018.6569%2022%2019.8284%2020.8284C21%2019.6569%2021%2017.7712%2021%2014V12C21%208.22876%2021%206.34315%2019.8284%205.17157C18.6569%204%2016.7712%204%2013%204Z%22%20stroke%3D%22currentColor%22%20stroke-linecap%3D%22round%22%20stroke-linejoin%3D%22round%22%20stroke-width%3D%221.5%22%2F%3E%3Cpath%20d%3D%22M3%2010H21%22%20stroke%3D%22currentColor%22%20stroke-linecap%3D%22round%22%20stroke-linejoin%3D%22round%22%20stroke-width%3D%221.5%22%2F%3E%3Cpath%20d%3D%22M11%2014H16M8%2014H8.00898M13%2018H8M16%2018H15.991%22%20stroke%3D%22currentColor%22%20stroke-linecap%3D%22round%22%20stroke-linejoin%3D%22round%22%20stroke-width%3D%221.5%22%2F%3E%3C%2Fsvg%3E",
	plus: "data:image/svg+xml,%3Csvg%20xmlns%3D%22http%3A%2F%2Fwww.w3.org%2F2000%2Fsvg%22%20viewBox%3D%220%200%2024%2024%22%20fill%3D%22none%22%3E%3Cpath%20d%3D%22M12%204V20M20%2012H4%22%20stroke%3D%22currentColor%22%20stroke-linecap%3D%22round%22%20stroke-linejoin%3D%22round%22%20stroke-width%3D%221.5%22%2F%3E%3C%2Fsvg%3E",
	project: "data:image/svg+xml,%3Csvg%20xmlns%3D%22http%3A%2F%2Fwww.w3.org%2F2000%2Fsvg%22%20viewBox%3D%220%200%2024%2024%22%20fill%3D%22none%22%3E%3Cpath%20d%3D%22M8%207H16.75C18.8567%207%2019.91%207%2020.6667%207.50559C20.9943%207.72447%2021.2755%208.00572%2021.4944%208.33329C22%209.08996%2022%2010.1433%2022%2012.25C22%2015.7612%2022%2017.5167%2021.1573%2018.7779C20.7926%2019.3238%2020.3238%2019.7926%2019.7779%2020.1573C18.5167%2021%2016.7612%2021%2013.25%2021H12C7.28595%2021%204.92893%2021%203.46447%2019.5355C2%2018.0711%202%2015.714%202%2011V7.94427C2%206.1278%202%205.21956%202.38032%204.53806C2.65142%204.05227%203.05227%203.65142%203.53806%203.38032C4.21956%203%205.1278%203%206.94427%203C8.10802%203%208.6899%203%209.19926%203.19101C10.3622%203.62712%2010.8418%204.68358%2011.3666%205.73313L12%207%22%20stroke%3D%22currentColor%22%20stroke-linecap%3D%22round%22%20stroke-width%3D%221.5%22%2F%3E%3C%2Fsvg%3E",
	settings: "data:image/svg+xml,%3Csvg%20xmlns%3D%22http%3A%2F%2Fwww.w3.org%2F2000%2Fsvg%22%20viewBox%3D%220%200%2024%2024%22%20fill%3D%22none%22%3E%3Cpath%20d%3D%22M3.99963%205.00055L9.99963%205.00031%22%20stroke%3D%22currentColor%22%20stroke-linecap%3D%22round%22%20stroke-width%3D%221.5%22%2F%3E%3Cpath%20d%3D%22M12.9996%205.00031L19.9996%205.00031%22%20stroke%3D%22currentColor%22%20stroke-linecap%3D%22round%22%20stroke-width%3D%221.5%22%2F%3E%3Cpath%20d%3D%22M15.9996%209.00031L15.9996%2015.0003%22%20stroke%3D%22currentColor%22%20stroke-linecap%3D%22round%22%20stroke-width%3D%221.5%22%2F%3E%3Cpath%20d%3D%22M9.99963%202.00031L9.99963%208.00031%22%20stroke%3D%22currentColor%22%20stroke-linecap%3D%22round%22%20stroke-width%3D%221.5%22%2F%3E%3Cpath%20d%3D%22M11.9996%2016.0003L11.9996%2022.0003%22%20stroke%3D%22currentColor%22%20stroke-linecap%3D%22round%22%20stroke-width%3D%221.5%22%2F%3E%3Cpath%20d%3D%22M15.9996%2012.0001L19.9996%2012.0003%22%20stroke%3D%22currentColor%22%20stroke-linecap%3D%22round%22%20stroke-width%3D%221.5%22%2F%3E%3Cpath%20d%3D%22M3.99963%2012.0005L12.9996%2012.0003%22%20stroke%3D%22currentColor%22%20stroke-linecap%3D%22round%22%20stroke-width%3D%221.5%22%2F%3E%3Cpath%20d%3D%22M11.9996%2019.0003L19.9996%2019.0003%22%20stroke%3D%22currentColor%22%20stroke-linecap%3D%22round%22%20stroke-width%3D%221.5%22%2F%3E%3Cpath%20d%3D%22M3.99963%2019.0005L8.99963%2019.0003%22%20stroke%3D%22currentColor%22%20stroke-linecap%3D%22round%22%20stroke-width%3D%221.5%22%2F%3E%3C%2Fsvg%3E",
	sidebar: "data:image/svg+xml,%3Csvg%20xmlns%3D%22http%3A%2F%2Fwww.w3.org%2F2000%2Fsvg%22%20viewBox%3D%220%200%2024%2024%22%20fill%3D%22none%22%3E%3Cpath%20d%3D%22M2%2012C2%208.31087%202%206.4663%202.81382%205.15877C3.1149%204.67502%203.48891%204.25427%203.91891%203.91554C5.08116%203%206.72077%203%2010%203H14C17.2792%203%2018.9188%203%2020.0811%203.91554C20.5111%204.25427%2020.8851%204.67502%2021.1862%205.15877C22%206.4663%2022%208.31087%2022%2012C22%2015.6891%2022%2017.5337%2021.1862%2018.8412C20.8851%2019.325%2020.5111%2019.7457%2020.0811%2020.0845C18.9188%2021%2017.2792%2021%2014%2021H10C6.72077%2021%205.08116%2021%203.91891%2020.0845C3.48891%2019.7457%203.1149%2019.325%202.81382%2018.8412C2%2017.5337%202%2015.6891%202%2012Z%22%20stroke%3D%22currentColor%22%20stroke-width%3D%221.5%22%2F%3E%3Cpath%20d%3D%22M9.5%203L9.5%2021%22%20stroke%3D%22currentColor%22%20stroke-linejoin%3D%22round%22%20stroke-width%3D%221.5%22%2F%3E%3Cpath%20d%3D%22M5%207H6M5%2010H6%22%20stroke%3D%22currentColor%22%20stroke-linecap%3D%22round%22%20stroke-linejoin%3D%22round%22%20stroke-width%3D%221.5%22%2F%3E%3C%2Fsvg%3E",
	someday: "data:image/svg+xml,%3Csvg%20xmlns%3D%22http%3A%2F%2Fwww.w3.org%2F2000%2Fsvg%22%20viewBox%3D%220%200%2024%2024%22%20fill%3D%22none%22%3E%3Ccircle%20cx%3D%2212%22%20cy%3D%2212%22%20r%3D%2210%22%20stroke%3D%22currentColor%22%20stroke-width%3D%221.5%22%2F%3E%3Cpath%20d%3D%22M12%208V12L14%2014%22%20stroke%3D%22currentColor%22%20stroke-linecap%3D%22round%22%20stroke-linejoin%3D%22round%22%20stroke-width%3D%221.5%22%2F%3E%3C%2Fsvg%3E",
	statistics: "data:image/svg+xml,%3Csvg%20xmlns%3D%22http%3A%2F%2Fwww.w3.org%2F2000%2Fsvg%22%20viewBox%3D%220%200%2024%2024%22%20fill%3D%22none%22%3E%3Cpath%20d%3D%22M7%2017L7%2013%22%20stroke%3D%22currentColor%22%20stroke-linecap%3D%22round%22%20stroke-width%3D%221.5%22%2F%3E%3Cpath%20d%3D%22M12%2017L12%207%22%20stroke%3D%22currentColor%22%20stroke-linecap%3D%22round%22%20stroke-width%3D%221.5%22%2F%3E%3Cpath%20d%3D%22M17%2017L17%2011%22%20stroke%3D%22currentColor%22%20stroke-linecap%3D%22round%22%20stroke-width%3D%221.5%22%2F%3E%3Cpath%20d%3D%22M2.5%2012C2.5%207.52166%202.5%205.28249%203.89124%203.89124C5.28249%202.5%207.52166%202.5%2012%202.5C16.4783%202.5%2018.7175%202.5%2020.1088%203.89124C21.5%205.28249%2021.5%207.52166%2021.5%2012C21.5%2016.4783%2021.5%2018.7175%2020.1088%2020.1088C18.7175%2021.5%2016.4783%2021.5%2012%2021.5C7.52166%2021.5%205.28249%2021.5%203.89124%2020.1088C2.5%2018.7175%202.5%2016.4783%202.5%2012Z%22%20stroke%3D%22currentColor%22%20stroke-linejoin%3D%22round%22%20stroke-width%3D%221.5%22%2F%3E%3C%2Fsvg%3E",
	trash: "data:image/svg+xml,%3Csvg%20xmlns%3D%22http%3A%2F%2Fwww.w3.org%2F2000%2Fsvg%22%20viewBox%3D%220%200%2024%2024%22%20fill%3D%22none%22%3E%3Cpath%20d%3D%22M19.5%205.5L18.8803%2015.5251C18.7219%2018.0864%2018.6428%2019.3671%2018.0008%2020.2879C17.6833%2020.7431%2017.2747%2021.1273%2016.8007%2021.416C15.8421%2022%2014.559%2022%2011.9927%2022C9.42312%2022%208.1383%2022%207.17905%2021.4149C6.7048%2021.1257%206.296%2020.7408%205.97868%2020.2848C5.33688%2019.3626%205.25945%2018.0801%205.10461%2015.5152L4.5%205.5%22%20stroke%3D%22currentColor%22%20stroke-linecap%3D%22round%22%20stroke-width%3D%221.5%22%2F%3E%3Cpath%20d%3D%22M3%205.5H21M16.0557%205.5L15.3731%204.09173C14.9196%203.15626%2014.6928%202.68852%2014.3017%202.39681C14.215%202.3321%2014.1231%202.27454%2014.027%202.2247C13.5939%202%2013.0741%202%2012.0345%202C10.9688%202%2010.436%202%209.99568%202.23412C9.8981%202.28601%209.80498%202.3459%209.71729%202.41317C9.32164%202.7167%209.10063%203.20155%208.65861%204.17126L8.05292%205.5%22%20stroke%3D%22currentColor%22%20stroke-linecap%3D%22round%22%20stroke-width%3D%221.5%22%2F%3E%3Cpath%20d%3D%22M9.5%2016.5L9.5%2010.5%22%20stroke%3D%22currentColor%22%20stroke-linecap%3D%22round%22%20stroke-width%3D%221.5%22%2F%3E%3Cpath%20d%3D%22M14.5%2016.5L14.5%2010.5%22%20stroke%3D%22currentColor%22%20stroke-linecap%3D%22round%22%20stroke-width%3D%221.5%22%2F%3E%3C%2Fsvg%3E",
	week: "data:image/svg+xml,%3Csvg%20xmlns%3D%22http%3A%2F%2Fwww.w3.org%2F2000%2Fsvg%22%20viewBox%3D%220%200%2024%2024%22%20fill%3D%22none%22%3E%3Cpath%20d%3D%22M16%202V6M8%202V6%22%20stroke%3D%22currentColor%22%20stroke-linecap%3D%22round%22%20stroke-linejoin%3D%22round%22%20stroke-width%3D%221.5%22%2F%3E%3Cpath%20d%3D%22M13%204H11C7.22876%204%205.34315%204%204.17157%205.17157C3%206.34315%203%208.22876%203%2012V14C3%2017.7712%203%2019.6569%204.17157%2020.8284C5.34315%2022%207.22876%2022%2011%2022H13C16.7712%2022%2018.6569%2022%2019.8284%2020.8284C21%2019.6569%2021%2017.7712%2021%2014V12C21%208.22876%2021%206.34315%2019.8284%205.17157C18.6569%204%2016.7712%204%2013%204Z%22%20stroke%3D%22currentColor%22%20stroke-linecap%3D%22round%22%20stroke-linejoin%3D%22round%22%20stroke-width%3D%221.5%22%2F%3E%3Cpath%20d%3D%22M3%2010H21%22%20stroke%3D%22currentColor%22%20stroke-linecap%3D%22round%22%20stroke-linejoin%3D%22round%22%20stroke-width%3D%221.5%22%2F%3E%3Cpath%20d%3D%22M10%2018.5002L9.99999%2013.8474C9.99999%2013.6557%209.86325%2013.5002%209.69458%2013.5002H9M14%2018.4983L15.4855%2013.8923C15.4951%2013.8626%2015.5%2013.8315%2015.5%2013.8002C15.5%2013.6346%2015.3657%2013.5002%2015.2%2013.5002L13%2013.5%22%20stroke%3D%22currentColor%22%20stroke-linecap%3D%22round%22%20stroke-linejoin%3D%22round%22%20stroke-width%3D%221.5%22%2F%3E%3C%2Fsvg%3E",
	display: "data:image/svg+xml,%3Csvg%20xmlns%3D%22http%3A%2F%2Fwww.w3.org%2F2000%2Fsvg%22%20viewBox%3D%220%200%2024%2024%22%20fill%3D%22none%22%3E%3Cpath%20d%3D%22M4%2011L4%2021%22%20stroke%3D%22currentColor%22%20stroke-linecap%3D%22round%22%20stroke-linejoin%3D%22round%22%20stroke-width%3D%221.5%22%2F%3E%3Cpath%20d%3D%22M19%2013L19%2021%22%20stroke%3D%22currentColor%22%20stroke-linecap%3D%22round%22%20stroke-linejoin%3D%22round%22%20stroke-width%3D%221.5%22%2F%3E%3Cpath%20d%3D%22M19%203L19%207%22%20stroke%3D%22currentColor%22%20stroke-linecap%3D%22round%22%20stroke-linejoin%3D%22round%22%20stroke-width%3D%221.5%22%2F%3E%3Cpath%20d%3D%22M11.5%203L11.5%2013%22%20stroke%3D%22currentColor%22%20stroke-linecap%3D%22round%22%20stroke-linejoin%3D%22round%22%20stroke-width%3D%221.5%22%2F%3E%3Cpath%20d%3D%22M4%203L4%205%22%20stroke%3D%22currentColor%22%20stroke-linecap%3D%22round%22%20stroke-linejoin%3D%22round%22%20stroke-width%3D%221.5%22%2F%3E%3Cpath%20d%3D%22M11.5%2019L11.5%2021%22%20stroke%3D%22currentColor%22%20stroke-linecap%3D%22round%22%20stroke-linejoin%3D%22round%22%20stroke-width%3D%221.5%22%2F%3E%3Cpath%20d%3D%22M2%209.5C2%209.03406%202%208.80109%202.07612%208.61732C2.17761%208.37229%202.37229%208.17761%202.61732%208.07612C2.80109%208%203.03406%208%203.5%208H4.5C4.96594%208%205.19891%208%205.38268%208.07612C5.62771%208.17761%205.82239%208.37229%205.92388%208.61732C6%208.80109%206%209.03406%206%209.5C6%209.96594%206%2010.1989%205.92388%2010.3827C5.82239%2010.6277%205.62771%2010.8224%205.38268%2010.9239C5.19891%2011%204.96594%2011%204.5%2011H3.5C3.03406%2011%202.80109%2011%202.61732%2010.9239C2.37229%2010.8224%202.17761%2010.6277%202.07612%2010.3827C2%2010.1989%202%209.96594%202%209.5Z%22%20stroke%3D%22currentColor%22%20stroke-linecap%3D%22round%22%20stroke-linejoin%3D%22round%22%20stroke-width%3D%221.5%22%2F%3E%3Cpath%20d%3D%22M17%2011.5C17%2011.0341%2017%2010.8011%2017.0761%2010.6173C17.1776%2010.3723%2017.3723%2010.1776%2017.6173%2010.0761C17.8011%2010%2018.0341%2010%2018.5%2010H19.5C19.9659%2010%2020.1989%2010%2020.3827%2010.0761C20.6277%2010.1776%2020.8224%2010.3723%2020.9239%2010.6173C21%2010.8011%2021%2011.0341%2021%2011.5C21%2011.9659%2021%2012.1989%2020.9239%2012.3827C20.8224%2012.6277%2020.6277%2012.8224%2020.3827%2012.9239C20.1989%2013%2019.9659%2013%2019.5%2013H18.5C18.0341%2013%2017.8011%2013%2017.6173%2012.9239C17.3723%2012.8224%2017.1776%2012.6277%2017.0761%2012.3827C17%2012.1989%2017%2011.9659%2017%2011.5Z%22%20stroke%3D%22currentColor%22%20stroke-linecap%3D%22round%22%20stroke-linejoin%3D%22round%22%20stroke-width%3D%221.5%22%2F%3E%3Cpath%20d%3D%22M9.5%2014.5C9.5%2014.0341%209.5%2013.8011%209.57612%2013.6173C9.67761%2013.3723%209.87229%2013.1776%2010.1173%2013.0761C10.3011%2013%2010.5341%2013%2011%2013H12C12.4659%2013%2012.6989%2013%2012.8827%2013.0761C13.1277%2013.1776%2013.3224%2013.3723%2013.4239%2013.6173C13.5%2013.8011%2013.5%2014.0341%2013.5%2014.5C13.5%2014.9659%2013.5%2015.1989%2013.4239%2015.3827C13.3224%2015.6277%2013.1277%2015.8224%2012.8827%2015.9239C12.6989%2016%2012.4659%2016%2012%2016H11C10.5341%2016%2010.3011%2016%2010.1173%2015.9239C9.87229%2015.8224%209.67761%2015.6277%209.57612%2015.3827C9.5%2015.1989%209.5%2014.9659%209.5%2014.5Z%22%20stroke%3D%22currentColor%22%20stroke-linecap%3D%22round%22%20stroke-linejoin%3D%22round%22%20stroke-width%3D%221.5%22%2F%3E%3C%2Fsvg%3E%0A",
	windowMin: "data:image/svg+xml,%3Csvg%20xmlns%3D%22http%3A%2F%2Fwww.w3.org%2F2000%2Fsvg%22%20viewBox%3D%220%200%2024%2024%22%20fill%3D%22none%22%3E%3Cpath%20d%3D%22M6%2012h12%22%20stroke%3D%22currentColor%22%20stroke-width%3D%222%22%20stroke-linecap%3D%22round%22%2F%3E%3C%2Fsvg%3E%0A",
	windowMax: "data:image/svg+xml,%3Csvg%20xmlns%3D%22http%3A%2F%2Fwww.w3.org%2F2000%2Fsvg%22%20viewBox%3D%220%200%2024%2024%22%20fill%3D%22none%22%3E%3Crect%20x%3D%226.5%22%20y%3D%226.5%22%20width%3D%2211%22%20height%3D%2211%22%20rx%3D%221.5%22%20stroke%3D%22currentColor%22%20stroke-width%3D%222%22%2F%3E%3C%2Fsvg%3E%0A",
	windowClose: "data:image/svg+xml,%3Csvg%20xmlns%3D%22http%3A%2F%2Fwww.w3.org%2F2000%2Fsvg%22%20viewBox%3D%220%200%2024%2024%22%20fill%3D%22none%22%3E%3Cpath%20d%3D%22m6%206%2012%2012M18%206%206%2018%22%20stroke%3D%22currentColor%22%20stroke-linecap%3D%22round%22%20stroke-width%3D%221.5%22%2F%3E%3C%2Fsvg%3E%0A",
	server: "data:image/svg+xml,%3Csvg%20xmlns%3D%22http%3A%2F%2Fwww.w3.org%2F2000%2Fsvg%22%20viewBox%3D%220%200%2024%2024%22%20fill%3D%22none%22%20stroke%3D%22currentColor%22%20stroke-width%3D%221.5%22%20stroke-linecap%3D%22round%22%20stroke-linejoin%3D%22round%22%3E%3Ccircle%20cx%3D%2212%22%20cy%3D%2212%22%20r%3D%222.6%22%2F%3E%3Cpath%20d%3D%22M12%209.4c0-3.2%201.1-5.9%202.8-5.9%201.6%200%202.3%202.5.9%205.1%22%2F%3E%3Cpath%20d%3D%22M14.6%2012c3.2%200%205.9%201.1%205.9%202.8%200%201.6-2.5%202.3-5.1.9%22%2F%3E%3Cpath%20d%3D%22M12%2014.6c0%203.2-1.1%205.9-2.8%205.9-1.6%200-2.3-2.5-.9-5.1%22%2F%3E%3Cpath%20d%3D%22M9.4%2012c-3.2%200-5.9-1.1-5.9-2.8%200-1.6%202.5-2.3%205.1-.9%22%2F%3E%3C%2Fsvg%3E",
	info: "data:image/svg+xml,%3Csvg%20xmlns%3D%22http%3A%2F%2Fwww.w3.org%2F2000%2Fsvg%22%20viewBox%3D%220%200%2024%2024%22%20fill%3D%22none%22%20stroke%3D%22currentColor%22%20stroke-width%3D%221.5%22%20stroke-linecap%3D%22round%22%20stroke-linejoin%3D%22round%22%3E%3Ccircle%20cx%3D%2212%22%20cy%3D%2212%22%20r%3D%229%22%2F%3E%3Cpath%20d%3D%22M12%2011v6%22%2F%3E%3Ccircle%20cx%3D%2212%22%20cy%3D%227.6%22%20r%3D%22.95%22%20fill%3D%22currentColor%22%20stroke%3D%22none%22%2F%3E%3C%2Fsvg%3E",
	palette: "data:image/svg+xml,%3Csvg%20xmlns%3D%22http%3A%2F%2Fwww.w3.org%2F2000%2Fsvg%22%20viewBox%3D%220%200%2024%2024%22%20fill%3D%22none%22%20stroke%3D%22currentColor%22%20stroke-width%3D%221.5%22%20stroke-linecap%3D%22round%22%20stroke-linejoin%3D%22round%22%3E%3Cpath%20d%3D%22M12%203a9%209%200%201%200%200%2018h1.5a2.1%202.1%200%200%200%200-4.2h-.6a1.9%201.9%200%200%201%200-3.8H16a5%205%200%200%200%205-5C21%205.3%2017%203%2012%203Z%22%2F%3E%3Ccircle%20cx%3D%227.8%22%20cy%3D%2210%22%20r%3D%221.1%22%20fill%3D%22currentColor%22%20stroke%3D%22none%22%2F%3E%3Ccircle%20cx%3D%2210.2%22%20cy%3D%226.8%22%20r%3D%221.1%22%20fill%3D%22currentColor%22%20stroke%3D%22none%22%2F%3E%3Ccircle%20cx%3D%2214.4%22%20cy%3D%226.6%22%20r%3D%221.1%22%20fill%3D%22currentColor%22%20stroke%3D%22none%22%2F%3E%3C%2Fsvg%3E",
	apps: "data:image/svg+xml,%3Csvg%20xmlns%3D%22http%3A%2F%2Fwww.w3.org%2F2000%2Fsvg%22%20viewBox%3D%220%200%2024%2024%22%20fill%3D%22none%22%20stroke%3D%22currentColor%22%20stroke-width%3D%221.5%22%20stroke-linecap%3D%22round%22%20stroke-linejoin%3D%22round%22%3E%3Crect%20x%3D%223.5%22%20y%3D%223.5%22%20width%3D%227%22%20height%3D%227%22%20rx%3D%222.2%22%2F%3E%3Crect%20x%3D%2213.5%22%20y%3D%223.5%22%20width%3D%227%22%20height%3D%227%22%20rx%3D%222.2%22%2F%3E%3Crect%20x%3D%223.5%22%20y%3D%2213.5%22%20width%3D%227%22%20height%3D%227%22%20rx%3D%222.2%22%2F%3E%3Crect%20x%3D%2213.5%22%20y%3D%2213.5%22%20width%3D%227%22%20height%3D%227%22%20rx%3D%222.2%22%2F%3E%3C%2Fsvg%3E",
	plug: "data:image/svg+xml,%3Csvg%20xmlns%3D%22http%3A%2F%2Fwww.w3.org%2F2000%2Fsvg%22%20viewBox%3D%220%200%2024%2024%22%20fill%3D%22none%22%20stroke%3D%22currentColor%22%20stroke-width%3D%221.5%22%20stroke-linecap%3D%22round%22%20stroke-linejoin%3D%22round%22%3E%3Cpath%20d%3D%22M9%203v5M15%203v5%22%2F%3E%3Cpath%20d%3D%22M6%208h12v3a6%206%200%200%201-6%206%206%206%200%200%201-6-6V8Z%22%2F%3E%3Cpath%20d%3D%22M12%2017v4%22%2F%3E%3C%2Fsvg%3E",
	database: "data:image/svg+xml,%3Csvg%20xmlns%3D%22http%3A%2F%2Fwww.w3.org%2F2000%2Fsvg%22%20viewBox%3D%220%200%2024%2024%22%20fill%3D%22none%22%20stroke%3D%22currentColor%22%20stroke-width%3D%221.5%22%20stroke-linecap%3D%22round%22%20stroke-linejoin%3D%22round%22%3E%3Cellipse%20cx%3D%2212%22%20cy%3D%226%22%20rx%3D%227.5%22%20ry%3D%223%22%2F%3E%3Cpath%20d%3D%22M4.5%206v6c0%201.66%203.36%203%207.5%203s7.5-1.34%207.5-3V6%22%2F%3E%3Cpath%20d%3D%22M4.5%2012v6c0%201.66%203.36%203%207.5%203s7.5-1.34%207.5-3v-6%22%2F%3E%3C%2Fsvg%3E",
	pulse: "data:image/svg+xml,%3Csvg%20xmlns%3D%22http%3A%2F%2Fwww.w3.org%2F2000%2Fsvg%22%20viewBox%3D%220%200%2024%2024%22%20fill%3D%22none%22%20stroke%3D%22currentColor%22%20stroke-width%3D%221.5%22%20stroke-linecap%3D%22round%22%20stroke-linejoin%3D%22round%22%3E%3Cpath%20d%3D%22M2.5%2012h4l2-5%203%2010%202.5-6%201.5%203h6%22%2F%3E%3C%2Fsvg%3E",
	monitor: "data:image/svg+xml,%3Csvg%20xmlns%3D%22http%3A%2F%2Fwww.w3.org%2F2000%2Fsvg%22%20viewBox%3D%220%200%2024%2024%22%20fill%3D%22none%22%20stroke%3D%22currentColor%22%20stroke-width%3D%221.5%22%20stroke-linecap%3D%22round%22%20stroke-linejoin%3D%22round%22%3E%3Crect%20x%3D%222.5%22%20y%3D%224%22%20width%3D%2219%22%20height%3D%2212.5%22%20rx%3D%222.6%22%2F%3E%3Cpath%20d%3D%22M9%2020.5h6M12%2016.5v4%22%2F%3E%3C%2Fsvg%3E",
	globe: "data:image/svg+xml,%3Csvg%20xmlns%3D%22http%3A%2F%2Fwww.w3.org%2F2000%2Fsvg%22%20viewBox%3D%220%200%2024%2024%22%20fill%3D%22none%22%20stroke%3D%22currentColor%22%20stroke-width%3D%221.5%22%20stroke-linecap%3D%22round%22%20stroke-linejoin%3D%22round%22%3E%3Ccircle%20cx%3D%2212%22%20cy%3D%2212%22%20r%3D%229%22%2F%3E%3Cpath%20d%3D%22M3.2%209h17.6M3.2%2015h17.6%22%2F%3E%3Cpath%20d%3D%22M12%203a14%2014%200%200%201%200%2018a14%2014%200%200%201%200-18Z%22%2F%3E%3C%2Fsvg%3E",
	key: "data:image/svg+xml,%3Csvg%20xmlns%3D%22http%3A%2F%2Fwww.w3.org%2F2000%2Fsvg%22%20viewBox%3D%220%200%2024%2024%22%20fill%3D%22none%22%20stroke%3D%22currentColor%22%20stroke-width%3D%221.5%22%20stroke-linecap%3D%22round%22%20stroke-linejoin%3D%22round%22%3E%3Ccircle%20cx%3D%228.2%22%20cy%3D%228.2%22%20r%3D%224.4%22%2F%3E%3Cpath%20d%3D%22M11.4%2011.4%2020%2020M17%2017l-2%202M14%2014l-2%202%22%2F%3E%3C%2Fsvg%3E",
	chip: "data:image/svg+xml,%3Csvg%20xmlns%3D%22http%3A%2F%2Fwww.w3.org%2F2000%2Fsvg%22%20viewBox%3D%220%200%2024%2024%22%20fill%3D%22none%22%20stroke%3D%22currentColor%22%20stroke-width%3D%221.5%22%20stroke-linecap%3D%22round%22%20stroke-linejoin%3D%22round%22%3E%3Crect%20x%3D%226.5%22%20y%3D%226.5%22%20width%3D%2211%22%20height%3D%2211%22%20rx%3D%222.6%22%2F%3E%3Cpath%20d%3D%22M10%203v3.5M14%203v3.5M10%2017.5V21M14%2017.5V21M3%2010h3.5M3%2014h3.5M17.5%2010H21M17.5%2014H21%22%2F%3E%3C%2Fsvg%3E",
	gear: "data:image/svg+xml,%3Csvg%20xmlns%3D%22http%3A%2F%2Fwww.w3.org%2F2000%2Fsvg%22%20viewBox%3D%220%200%2024%2024%22%20fill%3D%22none%22%20stroke%3D%22currentColor%22%20stroke-width%3D%221.5%22%20stroke-linecap%3D%22round%22%20stroke-linejoin%3D%22round%22%3E%3Ccircle%20cx%3D%2212%22%20cy%3D%2212%22%20r%3D%223.1%22%2F%3E%3Cpath%20d%3D%22M19.4%2013.4a7.6%207.6%200%200%200%200-2.8l1.9-1.4-2-3.4-2.2%201a7.6%207.6%200%200%200-2.4-1.4L14.3%202.2H9.7l-.4%202.9a7.6%207.6%200%200%200-2.4%201.4l-2.2-1-2%203.4%201.9%201.4a7.6%207.6%200%200%200%200%202.8l-1.9%201.4%202%203.4%202.2-1a7.6%207.6%200%200%200%202.4%201.4l.4%202.9h4.6l.4-2.9a7.6%207.6%200%200%200%202.4-1.4l2.2%201%202-3.4-1.9-1.4Z%22%2F%3E%3C%2Fsvg%3E",
	code: "data:image/svg+xml,%3Csvg%20xmlns%3D%22http%3A%2F%2Fwww.w3.org%2F2000%2Fsvg%22%20viewBox%3D%220%200%2024%2024%22%20fill%3D%22none%22%20stroke%3D%22currentColor%22%20stroke-width%3D%221.5%22%20stroke-linecap%3D%22round%22%20stroke-linejoin%3D%22round%22%3E%3Cpath%20d%3D%22M9%208.5%205%2012l4%203.5M15%208.5%2019%2012l-4%203.5%22%2F%3E%3C%2Fsvg%3E",
	search: "data:image/svg+xml,%3Csvg%20xmlns%3D%22http%3A%2F%2Fwww.w3.org%2F2000%2Fsvg%22%20viewBox%3D%220%200%2024%2024%22%20fill%3D%22none%22%20stroke%3D%22currentColor%22%20stroke-width%3D%221.5%22%20stroke-linecap%3D%22round%22%20stroke-linejoin%3D%22round%22%3E%3Ccircle%20cx%3D%2211%22%20cy%3D%2211%22%20r%3D%226.5%22%2F%3E%3Cpath%20d%3D%22M16%2016l4.4%204.4%22%2F%3E%3C%2Fsvg%3E",
	power: "data:image/svg+xml,%3Csvg%20xmlns%3D%22http%3A%2F%2Fwww.w3.org%2F2000%2Fsvg%22%20viewBox%3D%220%200%2024%2024%22%20fill%3D%22none%22%20stroke%3D%22currentColor%22%20stroke-width%3D%221.5%22%20stroke-linecap%3D%22round%22%20stroke-linejoin%3D%22round%22%3E%3Cpath%20d%3D%22M12%203v8%22%2F%3E%3Cpath%20d%3D%22M7.6%206.3a7.6%207.6%200%201%200%208.8%200%22%2F%3E%3C%2Fsvg%3E",
	chevron: "data:image/svg+xml,%3Csvg%20xmlns%3D%22http%3A%2F%2Fwww.w3.org%2F2000%2Fsvg%22%20viewBox%3D%220%200%2024%2024%22%20fill%3D%22none%22%20stroke%3D%22currentColor%22%20stroke-width%3D%221.5%22%20stroke-linecap%3D%22round%22%20stroke-linejoin%3D%22round%22%3E%3Cpath%20d%3D%22M9.5%206l6%206-6%206%22%2F%3E%3C%2Fsvg%3E",
	refresh: "data:image/svg+xml,%3Csvg%20xmlns%3D%22http%3A%2F%2Fwww.w3.org%2F2000%2Fsvg%22%20viewBox%3D%220%200%2024%2024%22%20fill%3D%22none%22%20stroke%3D%22currentColor%22%20stroke-width%3D%221.5%22%20stroke-linecap%3D%22round%22%20stroke-linejoin%3D%22round%22%3E%3Cpath%20d%3D%22M20%2011a8%208%200%201%200-2.7%207%22%2F%3E%3Cpath%20d%3D%22M20%204.6V11h-6.4%22%2F%3E%3C%2Fsvg%3E",
	shield: "data:image/svg+xml,%3Csvg%20xmlns%3D%22http%3A%2F%2Fwww.w3.org%2F2000%2Fsvg%22%20viewBox%3D%220%200%2024%2024%22%20fill%3D%22none%22%20stroke%3D%22currentColor%22%20stroke-width%3D%221.5%22%20stroke-linecap%3D%22round%22%20stroke-linejoin%3D%22round%22%3E%3Cpath%20d%3D%22M12%203%205%206v5.6c0%204.3%203%208%207%209.4%204-1.4%207-5.1%207-9.4V6l-7-3Z%22%2F%3E%3C%2Fsvg%3E",
	external: "data:image/svg+xml,%3Csvg%20xmlns%3D%22http%3A%2F%2Fwww.w3.org%2F2000%2Fsvg%22%20viewBox%3D%220%200%2024%2024%22%20fill%3D%22none%22%20stroke%3D%22currentColor%22%20stroke-width%3D%221.5%22%20stroke-linecap%3D%22round%22%20stroke-linejoin%3D%22round%22%3E%3Cpath%20d%3D%22M13.5%204.5H20V11%22%2F%3E%3Cpath%20d%3D%22M20%204.5%2011.5%2013%22%2F%3E%3Cpath%20d%3D%22M18%2014v3.5a2.5%202.5%200%200%201-2.5%202.5H6a2.5%202.5%200%200%201-2.5-2.5V9A2.5%202.5%200%200%201%206%206.5h3.5%22%2F%3E%3C%2Fsvg%3E"
};

//#endregion
//#region nsh-ui/components.tsx
function Icon(props) {
	return (() => {
		const __nsh_hv0 = element("image");
		bindProp(__nsh_hv0, "src", () => icons[props.name]);
		bindProp(__nsh_hv0, "style", () => ({
			width: props.size ?? 16,
			height: props.size ?? 16,
			tintColor: props.color
		}));
		return __nsh_hv0;
	})();
}

//#endregion
//#region nsh-ui/palettes.ts
/**
* Cobalt Foundry: forged steel greys lit by a cobalt arc. The Manager wears it
* as its signature scheme; every consumer may ship its own palettes next to
* this one, and the shape is the same so a choice can travel between apps.
*/
const cobaltFoundry = {
	background: "#090c15",
	shell: "#0d1019",
	card: "#101318",
	raised: "#181c25",
	input: "#1e222b",
	border: "#1e222b",
	foreground: "#ffffff",
	muted: "#717580",
	faint: "#8f9498",
	accent: "#1784fc",
	accentText: "#101318",
	danger: "#e67b71",
	dangerFill: "#3e1f24",
	success: "#3fbf7f"
};
/** The same cobalt palette for a light room: pale steel, same arc. */
const cobaltFoundryLight = {
	background: "#f7f8fa",
	shell: "#eff1f5",
	card: "#ffffff",
	raised: "#eef1f6",
	border: "#dde2ea",
	foreground: "#111820",
	muted: "#5f6a7a",
	faint: "#8c96a6",
	accent: "#1f6df5",
	accentText: "#ffffff",
	danger: "#d5373c",
	dangerFill: "#fdecec",
	success: "#1f8a5b"
};
function palette(key, name, colors) {
	return {
		key,
		name,
		colors
	};
}
const lightThemes = [
	palette("merino-light", "Merino Light", {
		...cobaltFoundryLight,
		background: "#f5f3ef",
		shell: "#eeeae4",
		card: "#ffffff",
		raised: "#f1ede7",
		border: "#e0dad1",
		foreground: "#221f1b",
		muted: "#6b645b",
		faint: "#948c82",
		accent: "#2563eb",
		accentText: "#ffffff"
	}),
	palette("alpine-milk", "Alpine Milk", {
		...cobaltFoundryLight,
		background: "#f7f9fb",
		shell: "#eef2f7",
		card: "#ffffff",
		raised: "#eaf0f7",
		border: "#dbe3ee",
		foreground: "#152030",
		muted: "#5b6a7d",
		faint: "#8794a8",
		accent: "#0f7bd4"
	}),
	palette("buttercream-diner", "Buttercream Diner", {
		...cobaltFoundryLight,
		background: "#fdf8ea",
		shell: "#f8f0dc",
		card: "#fffdf4",
		raised: "#f7eed8",
		border: "#eadfc2",
		foreground: "#2a2113",
		muted: "#736450",
		faint: "#9c8f7c",
		accent: "#d1622a",
		danger: "#c2402f"
	}),
	palette("coastal-linen", "Coastal Linen", {
		...cobaltFoundryLight,
		background: "#f3f8f7",
		shell: "#e9f2f1",
		card: "#ffffff",
		raised: "#e8f1f0",
		border: "#d5e4e2",
		foreground: "#132524",
		muted: "#566a69",
		faint: "#839796",
		accent: "#0f9aa8",
		success: "#149a72"
	})
];
const darkThemes = [
	palette("cinder-peak", "Cinder Peak", {
		...cobaltFoundry,
		background: "#121010",
		shell: "#161313",
		card: "#1c1818",
		raised: "#241f1f",
		border: "#2e2727",
		foreground: "#f1eae7",
		muted: "#a2968f",
		faint: "#736762",
		accent: "#f0743f",
		danger: "#e5544b",
		dangerFill: "#2b1614"
	}),
	palette("cobalt-foundry", "Cobalt Foundry", cobaltFoundry),
	palette("ember-hollow", "Ember Hollow", {
		...cobaltFoundry,
		background: "#0e0c09",
		shell: "#12100b",
		card: "#191509",
		raised: "#221c10",
		border: "#2d2515",
		foreground: "#f4ead6",
		muted: "#a6987c",
		faint: "#776b53",
		accent: "#f2a03d",
		danger: "#e2603f",
		dangerFill: "#2a1a10",
		success: "#9cbf4b"
	}),
	palette("heliotrope", "Heliotrope", {
		...cobaltFoundry,
		background: "#0c0a12",
		shell: "#100d17",
		card: "#16121f",
		raised: "#1e1929",
		border: "#291f38",
		foreground: "#ece7f8",
		muted: "#9a90b4",
		faint: "#6d6488",
		accent: "#b07cff",
		danger: "#ef5d8b",
		dangerFill: "#291322"
	})
];

//#endregion
//#region nsh-ui/settings.tsx
/** One hex colour nudged toward another: the sheen and the shade of a tile. */
function mix(hex, toward, amount) {
	const parse = (value) => {
		const clean = value.replace("#", "");
		return [
			0,
			2,
			4
		].map((index) => parseInt(clean.slice(index, index + 2), 16));
	};
	const from = parse(hex);
	const to = parse(toward);
	const channel = (index) => {
		const value = Math.round(from[index] + (to[index] - from[index]) * amount);
		return Math.max(0, Math.min(255, value)).toString(16).padStart(2, "0");
	};
	return `#${[
		0,
		1,
		2
	].map(channel).join("")}`;
}
/** Piecewise interpolation across a colour list. */
function along(colours, t) {
	const span = colours.length - 1;
	const at = Math.min(span - 1, Math.floor(t * span));
	const local = t * span - at;
	return mix(colours[at], colours[at + 1], local);
}
/**
* A tile's fill. The design paints a white sheen over an accent pair and shades
* the foot; NSH paints one background image, so the same three layers are
* sampled into stops here — thirteen of them, which is what a 24pt tile needs
* for the gloss to read as a gloss.
*/
function tileGradient(accent, accentTo) {
	const colours = accentTo === "spectrum" ? [
		"#f79411",
		"#13c370",
		"#1784fc",
		"#915bfc",
		"#fb3499"
	] : [accent, accentTo ?? accent];
	return `linear-gradient(180deg, ${Array.from({ length: 13 }, (_, index) => {
		const t = index / 12;
		const base = along(colours, t);
		const sheen = t <= .5 ? .23 * (1 - t / .5) : -.17 * ((t - .5) / .5);
		return `${sheen >= 0 ? mix(base, "#ffffff", sheen) : mix(base, "#000000", -sheen)} ${Math.round(t * 100)}%`;
	}).join(", ")})`;
}
/** The Mundus mark in a pill of its own — the running server's avatar. */
function LogoTile(props) {
	const size = props.size ?? settingsMetrics.logoTileSize;
	return (() => {
		const __nsh_hv1 = element("view");
		prop(__nsh_hv1, "class", "items-center justify-center");
		prop(__nsh_hv1, "style", {
			width: size,
			height: size,
			borderRadius: size / 2,
			backgroundImage: "linear-gradient(135deg, #93aeea 0%, #5b83d6 34%, #359ecb 100%)",
			borderWidth: 1,
			borderColor: "rgba(255,255,255,0.22)"
		});
		insert(__nsh_hv1, component(Icon, {
			name: "mundus",
			get size() {
				return Math.round(size * .56);
			},
			color: "#ffffff"
		}));
		return __nsh_hv1;
	})();
}
function SearchField(props) {
	return (() => {
		const __nsh_hv7 = element("view");
		prop(__nsh_hv7, "class", "w-full flex-row items-center gap-2 rounded-[10px] px-2.5");
		bindProp(__nsh_hv7, "style", () => ({
			height: settingsMetrics.searchHeight,
			backgroundColor: props.colors.input ?? props.colors.raised
		}));
		const __nsh_hv8 = element("input");
		bindProp(__nsh_hv8, "value", () => props.value);
		prop(__nsh_hv8, "onChange", (event) => props.onChange(event.value));
		bindProp(__nsh_hv8, "placeholder", () => props.placeholder);
		bindProp(__nsh_hv8, "accessibilityLabel", () => props.placeholder);
		prop(__nsh_hv8, "class", "flex-1 text-[13px]");
		bindProp(__nsh_hv8, "style", () => ({
			backgroundColor: "transparent",
			color: props.colors.foreground
		}));
		append(__nsh_hv7, __nsh_hv8);
		insert(__nsh_hv7, component(Icon, {
			name: "search",
			size: 16,
			get color() {
				return props.colors.faint;
			}
		}), __nsh_hv8);
		return __nsh_hv7;
	})();
}
function Card$1(props) {
	return (() => {
		const __nsh_hv22 = element("view");
		prop(__nsh_hv22, "class", "overflow-hidden");
		bindProp(__nsh_hv22, "style", () => ({
			backgroundColor: props.colors.card,
			borderRadius: settingsMetrics.cardRadius,
			padding: props.padded ? 12 : 0
		}));
		insert(__nsh_hv22, () => props.children);
		return __nsh_hv22;
	})();
}
/** One card row: optional avatar, title over an optional subtitle. */
function CardRow(props) {
	return (() => {
		const __nsh_hv23 = element("view");
		bindProp(__nsh_hv23, "onPress", () => props.onPress);
		bindProp(__nsh_hv23, "role", () => props.onPress ? "button" : void 0);
		prop(__nsh_hv23, "class", "flex-row items-center gap-2.5");
		bindProp(__nsh_hv23, "style", () => ({
			height: props.logo || props.icon ? settingsMetrics.cardRowHeight : void 0,
			minHeight: settingsMetrics.cardDenseRowHeight,
			paddingLeft: settingsMetrics.cardPaddingX,
			paddingRight: settingsMetrics.cardPaddingX,
			paddingTop: props.logo || props.icon ? 0 : settingsMetrics.cardDensePaddingY,
			paddingBottom: props.logo || props.icon ? 0 : settingsMetrics.cardDensePaddingY,
			borderBottomWidth: props.last ? 0 : 1,
			borderColor: props.colors.border
		}));
		const __nsh_hv25 = element("view");
		prop(__nsh_hv25, "class", "flex-1");
		prop(__nsh_hv25, "style", { gap: 4 });
		const __nsh_hv26 = element("text");
		bindProp(__nsh_hv26, "style", () => ({
			fontSize: 13,
			lineHeight: 18,
			fontWeight: "600",
			color: props.colors.foreground
		}));
		insert(__nsh_hv26, () => props.title);
		append(__nsh_hv25, __nsh_hv26);
		insert(__nsh_hv25, () => props.subtitle ? (() => {
			const __nsh_hv27 = element("text");
			bindProp(__nsh_hv27, "style", () => ({
				fontSize: 12,
				lineHeight: 16,
				fontWeight: "500",
				color: props.colors.muted
			}));
			insert(__nsh_hv27, () => props.subtitle);
			return __nsh_hv27;
		})() : null);
		append(__nsh_hv23, __nsh_hv25);
		insert(__nsh_hv23, () => props.logo ? component(LogoTile, {}) : props.icon ? (() => {
			const __nsh_hv24 = element("view");
			prop(__nsh_hv24, "class", "items-center justify-center");
			bindProp(__nsh_hv24, "style", () => ({
				width: 35,
				height: 35,
				borderRadius: 18,
				backgroundColor: props.iconFill,
				backgroundImage: props.iconFill ? void 0 : props.accent ? tileGradient(props.accent, props.accentTo) : `linear-gradient(-135deg, #151515 0%, #303030 100%)`,
				borderWidth: 1,
				borderColor: "#00000033"
			}));
			insert(__nsh_hv24, component(Icon, {
				get name() {
					return props.icon;
				},
				size: 20,
				get color() {
					return props.accent ? "#ffffff" : "#bfbfbf";
				}
			}));
			return __nsh_hv24;
		})() : null, __nsh_hv25);
		insert(__nsh_hv23, () => props.right ?? null);
		return __nsh_hv23;
	})();
}
/** A block standing where a value will be: the page is reading, it is not
* empty. It pulses, so it reads as motion and not as a disabled control. */
function Skeleton(props) {
	return (() => {
		const __nsh_hv28 = element("view");
		bindProp(__nsh_hv28, "style", () => ({
			width: props.width ?? "100%",
			height: props.height ?? 12,
			borderRadius: props.radius ?? 6,
			backgroundColor: props.colors.raised,
			opacity: .75,
			animationName: "pulse",
			animationDuration: 1200,
			animationTimingFunction: "ease-in-out"
		}));
		return __nsh_hv28;
	})();
}
/** One skeleton row, as tall as the `CardRow` it stands in for: the page keeps
* its height while it reads, so nothing jumps when the answers land. */
function SkeletonRow(props) {
	return (() => {
		const __nsh_hv29 = element("view");
		prop(__nsh_hv29, "class", "flex-row items-center gap-2.5");
		bindProp(__nsh_hv29, "style", () => ({
			height: settingsMetrics.cardRowHeight,
			paddingLeft: settingsMetrics.cardPaddingX,
			paddingRight: settingsMetrics.cardPaddingX,
			borderBottomWidth: props.last ? 0 : 1,
			borderColor: props.colors.border
		}));
		const __nsh_hv30 = element("view");
		prop(__nsh_hv30, "class", "flex-1");
		prop(__nsh_hv30, "style", { gap: 6 });
		insert(__nsh_hv30, [component(Skeleton, {
			get colors() {
				return props.colors;
			},
			width: "40%",
			height: 11
		}), component(Skeleton, {
			get colors() {
				return props.colors;
			},
			width: "62%",
			height: 9
		})]);
		append(__nsh_hv29, __nsh_hv30);
		insert(__nsh_hv29, () => props.avatar ? component(Skeleton, {
			get colors() {
				return props.colors;
			},
			width: 35,
			height: 35,
			radius: 18
		}) : null, __nsh_hv30);
		return __nsh_hv29;
	})();
}
/** A card of skeleton rows: what a page draws instead of «nothing here» while
* the Engine has not answered it yet. */
function SkeletonCard(props) {
	const rows = props.rows ?? 2;
	return component(Card$1, {
		get colors() {
			return props.colors;
		},
		get children() {
			return Array.from({ length: rows }, (_, index) => component(SkeletonRow, {
				key: `skeleton-${index}`,
				get colors() {
					return props.colors;
				},
				get avatar() {
					return props.avatar;
				},
				last: index === rows - 1
			}));
		}
	});
}
function TextInput(props) {
	return (() => {
		const __nsh_hv34 = element("input");
		bindProp(__nsh_hv34, "value", () => props.value);
		prop(__nsh_hv34, "onChange", (event) => props.onChange(event.value));
		bindProp(__nsh_hv34, "onSubmit", () => props.onSubmit ? (event) => props.onSubmit?.(event.text) : void 0);
		bindProp(__nsh_hv34, "placeholder", () => props.placeholder);
		bindProp(__nsh_hv34, "accessibilityLabel", () => props.accessibilityLabel ?? props.placeholder);
		prop(__nsh_hv34, "class", "h-8 rounded-[10px] px-2.5 text-[13px]");
		bindProp(__nsh_hv34, "style", () => ({
			backgroundColor: props.colors.input ?? props.colors.raised,
			color: props.colors.foreground
		}));
		return __nsh_hv34;
	})();
}
function PillButton(props) {
	const tone = props.tone ?? "neutral";
	const background = tone === "accent" ? props.colors.accent : tone === "danger" ? props.colors.dangerFill : props.colors.raised;
	const color = tone === "accent" ? props.colors.accentText : tone === "danger" ? props.colors.danger : props.colors.foreground;
	return (() => {
		const __nsh_hv35 = element("view");
		bindProp(__nsh_hv35, "onPress", () => props.disabled ? void 0 : props.onPress);
		prop(__nsh_hv35, "role", "button");
		bindProp(__nsh_hv35, "accessibilityLabel", () => props.label);
		bindProp(__nsh_hv35, "accessibilityState", () => ({ disabled: !!props.disabled }));
		prop(__nsh_hv35, "hoverStyle", { opacity: .9 });
		prop(__nsh_hv35, "class", "items-center justify-center rounded-full");
		bindProp(__nsh_hv35, "style", () => ({
			paddingLeft: 8,
			paddingRight: 8,
			paddingTop: 4,
			paddingBottom: 4,
			backgroundColor: background,
			opacity: props.disabled ? .5 : 1,
			cursor: props.disabled ? "default" : "pointer"
		}));
		const __nsh_hv36 = element("text");
		prop(__nsh_hv36, "style", {
			fontSize: 13,
			lineHeight: 15,
			fontWeight: "500",
			color
		});
		insert(__nsh_hv36, () => props.label);
		append(__nsh_hv35, __nsh_hv36);
		return __nsh_hv35;
	})();
}
function Switch(props) {
	const off = !props.value;
	const SIDE = 2;
	const KNOB = 18;
	return (() => {
		const __nsh_hv37 = element("view");
		prop(__nsh_hv37, "onPress", () => props.onChange(!props.value));
		prop(__nsh_hv37, "role", "switch");
		bindProp(__nsh_hv37, "accessibilityLabel", () => props.accessibilityLabel);
		bindProp(__nsh_hv37, "accessibilityState", () => ({ checked: props.value }));
		prop(__nsh_hv37, "class", "justify-center");
		bindProp(__nsh_hv37, "style", () => ({
			width: 44,
			height: 22,
			borderRadius: 11,
			backgroundColor: props.value ? props.colors.accent : props.colors.input ?? props.colors.raised,
			boxShadow: off ? [{
				x: 0,
				y: 0,
				spread: 1,
				color: "#2f3543",
				inset: true
			}] : void 0,
			cursor: "pointer",
			transitionProperty: "background-color",
			transitionDuration: 160,
			transitionTimingFunction: "ease-out"
		}));
		const __nsh_hv38 = element("view");
		bindProp(__nsh_hv38, "style", () => ({
			position: "absolute",
			width: KNOB,
			height: KNOB,
			borderRadius: KNOB / 2,
			left: SIDE,
			top: SIDE,
			backgroundColor: "#ffffff",
			boxShadow: "0 1px 1.75px #00000038",
			transform: `translateX(${props.value ? 22 : 0}px)`,
			transitionProperty: "transform",
			transitionDuration: 160,
			transitionTimingFunction: "cubic-bezier(0.4, 0, 0.2, 1)"
		}));
		append(__nsh_hv37, __nsh_hv38);
		insert(__nsh_hv37, () => off ? (() => {
			const __nsh_hv39 = element("view");
			prop(__nsh_hv39, "style", {
				position: "absolute",
				width: 6,
				height: 6,
				borderRadius: 3,
				borderWidth: .6,
				borderColor: "#ffffff",
				opacity: .75,
				left: 32,
				top: 8
			});
			return __nsh_hv39;
		})() : null);
		return __nsh_hv37;
	})();
}
function StatusDot(props) {
	const tone = props.tone ?? "success";
	const color = tone === "success" ? props.colors.success : tone === "danger" ? props.colors.danger : props.colors.muted;
	return (() => {
		const __nsh_hv40 = element("view");
		prop(__nsh_hv40, "style", {
			width: 7,
			height: 7,
			borderRadius: 4,
			backgroundColor: color
		});
		return __nsh_hv40;
	})();
}

//#endregion
//#region navigation.ts
/**
* Sidebar groups of the Manager. The first group answers "is my Mundus well",
* the second where its data comes from and what that data weighs, the third the
* machines and their data, and the last the app's own configuration.
*/
const navigation = [
	{
		id: "server",
		entries: [{
			route: "server",
			label: "Сервер",
			icon: "server",
			accent: "#3b82f6",
			accentTo: "#359ecb"
		}]
	},
	{
		id: "running",
		entries: [
			{
				route: "sources",
				label: "Источники",
				icon: "globe",
				accent: "#915bfc",
				accentTo: "#fb3499"
			},
			{
				route: "storage",
				label: "Хранилище",
				icon: "database",
				accent: "#15b8a4",
				accentTo: "#1784fc"
			},
			{
				route: "activity",
				label: "Активность",
				icon: "pulse",
				accent: "#fa6710",
				accentTo: "#fc2d3e"
			}
		]
	},
	{
		id: "machines",
		entries: [{
			route: "devices",
			label: "Девайсы",
			icon: "monitor",
			accent: "#1784fc",
			accentTo: "#15b8a4"
		}]
	},
	{
		id: "config",
		entries: [{
			route: "settings",
			label: "Настройки",
			icon: "gear",
			accent: "#777777",
			accentTo: "#777777"
		}]
	}
];

//#endregion
//#region history.ts
/**
* Where the pages have been, so the header's anchors can walk back and forth.
*
* The sidebar and the Engine's `navigate` event both land here: a page reached
* from either place is a step the anchors can undo. A route that equals the
* current one is not a step — pressing the sidebar row you are already on must
* not fill the history with the same page.
*/
const initial = globalThis.__MUNDUS_MANAGER_ROUTE__ ?? "server";
const stack = signal([initial]);
const at = signal(0);
const currentRoute = () => stack()[at()];
function go(route) {
	if (route === currentRoute()) return;
	const kept = stack().slice(0, at() + 1);
	stack.set([...kept, route]);
	at.set(kept.length);
}

//#endregion
//#region chrome.ts
/** The draggable band above the page content. */
const TITLEBAR_HEIGHT = 48;
function reservesCaptions() {
	const host = platform();
	return host === "win32" || host === "windows";
}
/** The width of the strip the caption buttons take, in points. */
function captionStrip() {
	return reservesCaptions() ? 88 : 0;
}
/** Below the lights: the three buttons, then air, so the two bands read apart. */
const MAC_LIGHTS_INSET = 48;
/**
* The page header's height. macOS puts the traffic lights a shade lower than
* the band a Windows caption sits in, so the title needs a taller row to line
* up with them; the window's own titlebar is not resized.
*/
function headerHeight() {
	const host = platform();
	if (host === "darwin" || host === "macos") return 48;
	return 48;
}
/**
* The space above the sidebar's search field.
*
* macOS draws the traffic lights over the field's own corner, so the field
* starts below the band they sit in. Windows draws its caption buttons at the
* far right, and the sidebar's first row (search) shares that band — centred in
* it, which is what puts the field level with the window controls instead of
* 2 pt under the top edge.
*/
function sidebarTopInset(searchHeight) {
	const host = platform();
	if (host === "darwin" || host === "macos") return MAC_LIGHTS_INSET;
	if (host === "win32" || host === "windows") return (48 - searchHeight) / 2;
	return 16;
}

//#endregion
//#region sidebar.tsx
/**
* A colour moved toward black or white.
*
* The kit's tiles are gradient plates with a white sheen — the colour language
* of a launcher. Mundus wears one flat plate per row, a shade darker than the
* page, so the glyph carries the meaning and the sidebar stays quiet. NSH
* paints a gradient, so the plate is a single solid colour here.
*/
function shade(hex, amount, toward = "black") {
	const parse = (value) => {
		const clean = value.replace("#", "");
		return [
			0,
			2,
			4
		].map((index) => parseInt(clean.slice(index, index + 2), 16));
	};
	const from = parse(hex);
	const target = toward === "black" ? [
		0,
		0,
		0
	] : [
		255,
		255,
		255
	];
	const channel = (index) => {
		const value = Math.round(from[index] + (target[index] - from[index]) * amount);
		return Math.max(0, Math.min(255, value)).toString(16).padStart(2, "0");
	};
	return `#${[
		0,
		1,
		2
	].map(channel).join("")}`;
}
/** The sidebar's own rhythm: roomier than the kit's, which packs rows tight. */
const GAP = {
	padX: 12,
	rowPadX: 12,
	rowHeight: 36,
	logoRowHeight: 48,
	searchGap: 10,
	groupGap: 14,
	entryGap: 2,
	tileLabel: 10
};
/** The tile is smaller than the kit's: a plate, not a badge. */
const TILE = 22;
/** The plate every row's glyph sits on: the page colour, a shade deeper. */
function plateColor(colors) {
	return shade(colors.background, .22);
}
/** The Mundus mark in a pill of its own — the running server's avatar. */
function MarkTile(props) {
	const size = props.size ?? settingsMetrics.logoTileSize;
	return (() => {
		const __nsh_hv0 = element("view");
		prop(__nsh_hv0, "class", "items-center justify-center");
		prop(__nsh_hv0, "style", {
			width: size,
			height: size,
			borderRadius: size / 2,
			backgroundImage: "linear-gradient(135deg, #93aeea 0%, #5b83d6 34%, #359ecb 100%)",
			borderWidth: 1,
			borderColor: "rgba(255,255,255,0.22)"
		});
		insert(__nsh_hv0, component(Icon, {
			name: "mundus",
			get size() {
				return Math.round(size * .56);
			},
			color: "#ffffff"
		}));
		return __nsh_hv0;
	})();
}
/** One glyph on a flat plate: no sheen, no hue, the page's own colour. */
function SidebarTile(props) {
	return (() => {
		const __nsh_hv1 = element("view");
		prop(__nsh_hv1, "class", "items-center justify-center");
		bindProp(__nsh_hv1, "style", () => ({
			width: TILE,
			height: TILE,
			borderRadius: 6,
			backgroundColor: plateColor(props.colors),
			borderWidth: 1,
			borderColor: "rgba(255,255,255,0.045)"
		}));
		insert(__nsh_hv1, component(Icon, {
			get name() {
				return props.icon;
			},
			get size() {
				return Math.round(TILE * .7);
			},
			get color() {
				return props.colors.foreground;
			}
		}));
		return __nsh_hv1;
	})();
}
function SidebarRow(props) {
	return (() => {
		const __nsh_hv2 = element("view");
		bindProp(__nsh_hv2, "onPress", () => props.onPress);
		prop(__nsh_hv2, "role", "button");
		bindProp(__nsh_hv2, "accessibilityLabel", () => props.label);
		bindProp(__nsh_hv2, "accessibilityState", () => ({ selected: props.selected }));
		prop(__nsh_hv2, "class", "flex-row items-center rounded-[10px]");
		bindProp(__nsh_hv2, "style", () => ({
			height: props.caption ? GAP.logoRowHeight : GAP.rowHeight,
			gap: GAP.tileLabel,
			paddingLeft: GAP.rowPadX,
			paddingRight: GAP.rowPadX,
			backgroundColor: props.selected ? props.colors.raised : "transparent"
		}));
		const __nsh_hv3 = element("view");
		bindProp(__nsh_hv3, "style", () => ({ marginTop: props.caption || props.logo ? 0 : -1 }));
		insert(__nsh_hv3, () => props.logo ? component(MarkTile, {}) : component(SidebarTile, {
			get icon() {
				return props.icon;
			},
			get colors() {
				return props.colors;
			}
		}));
		const __nsh_hv4 = element("view");
		prop(__nsh_hv4, "class", "flex-1");
		prop(__nsh_hv4, "style", { gap: 2 });
		const __nsh_hv5 = element("text");
		bindProp(__nsh_hv5, "style", () => ({
			fontSize: 14,
			fontWeight: "500",
			lineHeight: 20,
			color: props.colors.foreground
		}));
		insert(__nsh_hv5, () => props.label);
		append(__nsh_hv4, __nsh_hv5);
		insert(__nsh_hv4, () => props.caption ? (() => {
			const __nsh_hv6 = element("text");
			bindProp(__nsh_hv6, "style", () => ({
				fontSize: 12,
				lineHeight: 16,
				fontWeight: "500",
				color: props.colors.muted
			}));
			insert(__nsh_hv6, () => props.caption);
			return __nsh_hv6;
		})() : null);
		append(__nsh_hv2, __nsh_hv3);
		append(__nsh_hv2, __nsh_hv4);
		return __nsh_hv2;
	})();
}
/**
* The update control at the bottom of the sidebar — not a banner over the
* page. An available version glows blue («Обновление», press to download); a
* downloaded package glows green («Установить и перезапустить»). Nothing is
* downloaded or installed without a press here. Up to date: no row at all.
*
* A plain function, not a component: the host patches one state object in
* place, and a component boundary would keep the first state's button on
* screen after the Engine moved the update along.
*/
function UpdateButton(props) {
	const { colors, updates } = props;
	const button = (background, ink, label, caption, onPress) => (() => {
		const __nsh_hv7 = element("view");
		prop(__nsh_hv7, "onPress", onPress);
		prop(__nsh_hv7, "role", "button");
		prop(__nsh_hv7, "accessibilityLabel", label);
		prop(__nsh_hv7, "class", "flex-row items-center rounded-[10px]");
		prop(__nsh_hv7, "hoverStyle", { opacity: .9 });
		bindProp(__nsh_hv7, "style", () => ({
			marginTop: GAP.searchGap,
			gap: GAP.tileLabel,
			paddingLeft: GAP.rowPadX,
			paddingRight: GAP.rowPadX,
			paddingTop: 8,
			paddingBottom: 8,
			backgroundColor: background
		}));
		const __nsh_hv8 = element("view");
		prop(__nsh_hv8, "class", "flex-1");
		prop(__nsh_hv8, "style", { gap: 1 });
		const __nsh_hv9 = element("text");
		prop(__nsh_hv9, "style", {
			fontSize: 13,
			fontWeight: "600",
			lineHeight: 16,
			color: ink
		});
		insert(__nsh_hv9, label);
		append(__nsh_hv8, __nsh_hv9);
		insert(__nsh_hv8, () => caption ? (() => {
			const __nsh_hv10 = element("text");
			prop(__nsh_hv10, "style", {
				fontSize: 11,
				lineHeight: 14,
				color: ink
			});
			insert(__nsh_hv10, caption);
			return __nsh_hv10;
		})() : null);
		append(__nsh_hv7, __nsh_hv8);
		insert(__nsh_hv7, component(Icon, {
			name: "refresh",
			size: 16,
			color: ink
		}), __nsh_hv8);
		return __nsh_hv7;
	})();
	if (updates.state === "downloading" || updates.percent > 0 && updates.percent < 100) {
		const percent = Math.max(0, Math.min(100, Math.round(updates.percent)));
		const fillWidth = percent / 100 * (settingsMetrics.sidebarWidth - GAP.padX * 2);
		return (() => {
			const __nsh_hv11 = element("view");
			prop(__nsh_hv11, "class", "relative flex-row items-center overflow-hidden rounded-[10px]");
			bindProp(__nsh_hv11, "style", () => ({
				marginTop: GAP.searchGap,
				backgroundColor: plateColor(colors)
			}));
			const __nsh_hv12 = element("view");
			prop(__nsh_hv12, "class", "absolute");
			bindProp(__nsh_hv12, "style", () => ({
				left: 0,
				top: 0,
				bottom: 0,
				width: fillWidth,
				borderRadius: 10,
				backgroundColor: colors.accent
			}));
			const __nsh_hv13 = element("view");
			prop(__nsh_hv13, "class", "flex-1 flex-row items-center");
			bindProp(__nsh_hv13, "style", () => ({
				gap: GAP.tileLabel,
				paddingLeft: GAP.rowPadX,
				paddingRight: GAP.rowPadX,
				paddingTop: 8,
				paddingBottom: 8
			}));
			const __nsh_hv14 = element("view");
			prop(__nsh_hv14, "class", "flex-1");
			prop(__nsh_hv14, "style", { gap: 1 });
			const __nsh_hv15 = element("text");
			bindProp(__nsh_hv15, "style", () => ({
				fontSize: 13,
				fontWeight: "600",
				lineHeight: 16,
				color: colors.foreground
			}));
			const __nsh_hv16 = text("Загружается");
			append(__nsh_hv15, __nsh_hv16);
			append(__nsh_hv14, __nsh_hv15);
			insert(__nsh_hv14, () => updates.newVersion ? (() => {
				const __nsh_hv17 = element("text");
				bindProp(__nsh_hv17, "style", () => ({
					fontSize: 11,
					lineHeight: 14,
					color: colors.muted
				}));
				insert(__nsh_hv17, () => `Версия ${updates.newVersion}`);
				return __nsh_hv17;
			})() : null);
			const __nsh_hv18 = element("text");
			bindProp(__nsh_hv18, "style", () => ({
				fontSize: 13,
				fontWeight: "600",
				lineHeight: 16,
				color: colors.accent
			}));
			insert(__nsh_hv18, percent > 0 ? `${percent}%` : "…");
			append(__nsh_hv13, __nsh_hv14);
			append(__nsh_hv13, __nsh_hv18);
			insert(__nsh_hv13, component(Icon, {
				name: "refresh",
				size: 16,
				get color() {
					return colors.accent;
				}
			}), __nsh_hv14);
			append(__nsh_hv11, __nsh_hv12);
			append(__nsh_hv11, __nsh_hv13);
			return __nsh_hv11;
		})();
	}
	if (updates.canInstall || updates.state === "downloaded") return button(colors.success, colors.background, "Установить и перезапустить", updates.newVersion ? `Версия ${updates.newVersion}` : null, () => props.onCommand("updates.install"));
	if (updates.state === "available" && updates.newVersion && !updates.deferred) return button(colors.accent, colors.accentText, "Обновление", `Версия ${updates.newVersion}`, () => props.onCommand("updates.download"));
	return null;
}
/**
* The sidebar. Its own column, so the window can keep the search field clear of
* the traffic lights: macOS puts them over the top-left corner, and a field
* starting at the very top sits under them.
*/
function Sidebar(props) {
	const query = props.search.trim().toLowerCase();
	return (() => {
		const __nsh_hv19 = element("view");
		prop(__nsh_hv19, "class", "h-full shrink-0 flex-col");
		bindProp(__nsh_hv19, "style", () => ({
			width: settingsMetrics.sidebarWidth,
			backgroundColor: props.colors.shell,
			paddingTop: props.topInset,
			paddingBottom: settingsMetrics.sidebarTop,
			paddingLeft: GAP.padX,
			paddingRight: GAP.padX
		}));
		const __nsh_hv20 = element("view");
		prop(__nsh_hv20, "class", "min-h-0 flex-1 flex-col");
		bindProp(__nsh_hv20, "style", () => ({ gap: GAP.searchGap }));
		const __nsh_hv21 = element("scroll");
		prop(__nsh_hv21, "scrollbar", false);
		prop(__nsh_hv21, "class", "min-h-0 flex-1");
		const __nsh_hv22 = element("view");
		bindProp(__nsh_hv22, "style", () => ({ gap: GAP.groupGap }));
		insert(__nsh_hv22, () => props.groups.map((group, index) => {
			const entries = group.entries.filter((entry) => !query || entry.label.toLowerCase().includes(query));
			if (!entries.length) return null;
			return (() => {
				const __nsh_hv23 = element("view");
				bindProp(__nsh_hv23, "key", () => group.id);
				bindProp(__nsh_hv23, "style", () => ({
					gap: GAP.entryGap,
					marginBottom: index === 0 ? 0 : 0
				}));
				insert(__nsh_hv23, () => entries.map((entry) => component(SidebarRow, {
					get key() {
						return entry.route;
					},
					get label() {
						return entry.label;
					},
					get icon() {
						return entry.icon;
					},
					get caption() {
						return entry.caption;
					},
					get logo() {
						return entry.route === "server";
					},
					get selected() {
						return props.current === entry.route;
					},
					get colors() {
						return props.colors;
					},
					onPress: () => props.onNavigate(entry.route)
				})));
				return __nsh_hv23;
			})();
		}));
		append(__nsh_hv21, __nsh_hv22);
		append(__nsh_hv20, __nsh_hv21);
		insert(__nsh_hv20, component(SearchField, {
			get value() {
				return props.search;
			},
			placeholder: "Поиск настроек",
			get colors() {
				return props.colors;
			},
			get onChange() {
				return props.onSearch;
			}
		}), __nsh_hv21);
		append(__nsh_hv19, __nsh_hv20);
		insert(__nsh_hv19, () => UpdateButton({
			colors: props.colors,
			updates: props.updates,
			onCommand: props.onCommand
		}));
		return __nsh_hv19;
	})();
}

//#endregion
//#region host.ts
/**
* The host's own window: things the pages ask for and only the shell can do.
*
* A press that drags the window is one of them, and *who* moves it depends on
* whose window it is. The dev host (`nsh dev`) owns its window — it draws the
* caption buttons, reports their strip in `titleBar().right`, hit-tests the
* `windowDrag` areas itself and lets Windows move the window from them. An
* embedding host (`manager.exe`) reports nothing reserved and swallows the
* press in its surface before Windows can act on it (`Window::start_window_move`
* is an empty default on Windows), so the press has to ask the host's own Win32
* code over the bridge.
*/
let command$1;
function connectHost(send) {
	command$1 = send;
}
/** A press here moves the window, by whichever of the two means applies. */
function dragBinding() {
	return titleBar().right > 0 ? { desktop: { windowDrag: true } } : { onPressDown: () => command$1?.("window.drag") };
}

//#endregion
//#region page.tsx
/**
* A page's body while its data has not arrived: skeleton cards instead of the
* empty states the page would otherwise show, so a read in flight never reads
* as «nothing here». The page's own heading and controls stay outside this, so
* its shape is the same before and after the answers land.
*/
function Pending(props) {
	return [() => props.cold ? component(SkeletonCard, {
		get colors() {
			return props.colors;
		},
		get rows() {
			return props.rows ?? 3;
		},
		get avatar() {
			return props.avatar;
		}
	}) : props.children];
}
/**
* The band over the sheet: an empty row the window is dragged by, floating over
* the sheet's top edge the way Atlas keeps its bar over a page without tabs.
* Nothing of the pages lives here — no back and forward buttons, the sidebar
* owns the route — and it stops where the caption buttons start, so a press on
* one of them is never a titlebar press.
*/
function PageBar() {
	return (() => {
		const __nsh_hv0 = element("view");
		prop(__nsh_hv0, "class", "absolute left-0 right-0 top-0 flex-row items-center");
		bindProp(__nsh_hv0, "style", () => ({
			height: headerHeight(),
			marginRight: captionStrip()
		}));
		spread(__nsh_hv0, dragBinding());
		return __nsh_hv0;
	})();
}
/**
* The sheet the page lies on: rounded off from the sidebar and the window's
* edges, with a hairline border, so the shell's tone shows in the gap around it.
* Atlas's own shape, carried by every page of the Manager.
*/
function Sheet(props) {
	return (() => {
		const __nsh_hv1 = element("view");
		prop(__nsh_hv1, "class", "relative min-h-0 min-w-0 flex-1");
		bindProp(__nsh_hv1, "style", () => ({
			marginLeft: 8,
			marginTop: 8,
			marginRight: 8,
			marginBottom: 8,
			borderRadius: 14,
			borderWidth: 1,
			borderColor: props.colors.border,
			backgroundColor: props.colors.background,
			overflow: "hidden"
		}));
		const __nsh_hv2 = element("view");
		prop(__nsh_hv2, "class", "absolute left-0 right-0 top-0");
		bindProp(__nsh_hv2, "style", () => ({
			height: 40,
			pointerEvents: "none",
			backgroundImage: `linear-gradient(180deg, ${props.colors.background} 0%, ${props.colors.background} 80%, ${props.colors.background}00 100%)`
		}));
		append(__nsh_hv1, __nsh_hv2);
		insert(__nsh_hv1, () => props.children, __nsh_hv2);
		return __nsh_hv1;
	})();
}
function Page(props) {
	return (() => {
		const __nsh_hv3 = element("scroll");
		prop(__nsh_hv3, "scrollbar", false);
		prop(__nsh_hv3, "class", "min-h-0 flex-1");
		bindProp(__nsh_hv3, "style", () => ({ backgroundColor: props.colors.background }));
		const __nsh_hv4 = element("view");
		prop(__nsh_hv4, "class", "w-full");
		bindProp(__nsh_hv4, "style", () => ({
			paddingLeft: 26,
			paddingRight: 26,
			paddingTop: 40,
			paddingBottom: settingsMetrics.pageBottom
		}));
		const __nsh_hv5 = element("view");
		prop(__nsh_hv5, "class", "flex-row items-center");
		prop(__nsh_hv5, "style", {
			marginBottom: 8 * 2,
			gap: 12
		});
		const __nsh_hv6 = element("view");
		prop(__nsh_hv6, "class", "min-w-0 flex-col");
		prop(__nsh_hv6, "style", { gap: 4 });
		insert(__nsh_hv6, [() => props.title ? (() => {
			const __nsh_hv7 = element("text");
			bindProp(__nsh_hv7, "style", () => ({
				fontSize: 24,
				lineHeight: 30,
				fontWeight: "700",
				color: props.colors.foreground
			}));
			insert(__nsh_hv7, () => props.title);
			return __nsh_hv7;
		})() : null, () => props.hint ? (() => {
			const __nsh_hv8 = element("text");
			bindProp(__nsh_hv8, "style", () => ({
				fontSize: 13,
				lineHeight: 19,
				color: props.colors.muted
			}));
			insert(__nsh_hv8, () => props.hint);
			return __nsh_hv8;
		})() : null]);
		const __nsh_hv9 = element("view");
		prop(__nsh_hv9, "class", "flex-1");
		append(__nsh_hv5, __nsh_hv6);
		append(__nsh_hv5, __nsh_hv9);
		insert(__nsh_hv5, () => props.actions ?? null);
		const __nsh_hv10 = element("view");
		prop(__nsh_hv10, "style", { gap: 36 });
		insert(__nsh_hv10, () => props.children);
		append(__nsh_hv4, __nsh_hv5);
		append(__nsh_hv4, __nsh_hv10);
		append(__nsh_hv3, __nsh_hv4);
		return __nsh_hv3;
	})();
}
/**
* A section's heading: Atlas reads it a size over the page's body and a weight
* heavier, so a page scans by its sections before it reads a row. The kit's own
* `SectionLabel` is 13/500, and the vendored kit is not ours to re-format.
*/
function SectionLabel(props) {
	return (() => {
		const __nsh_hv11 = element("view");
		prop(__nsh_hv11, "class", "flex-row items-center justify-between");
		prop(__nsh_hv11, "style", {
			marginBottom: 12,
			paddingLeft: 10
		});
		const __nsh_hv12 = element("text");
		bindProp(__nsh_hv12, "style", () => ({
			fontSize: 12,
			lineHeight: 19,
			fontWeight: "600",
			color: props.colors.foreground
		}));
		insert(__nsh_hv12, () => props.children);
		append(__nsh_hv11, __nsh_hv12);
		insert(__nsh_hv11, () => props.right ?? null);
		return __nsh_hv11;
	})();
}
/** A card's fill and its Atlas radius, so every block on a page agrees. */
function Card(props) {
	return (() => {
		const __nsh_hv13 = element("view");
		prop(__nsh_hv13, "class", "rounded-xl border overflow-hidden");
		bindProp(__nsh_hv13, "style", () => ({
			backgroundColor: props.colors.card,
			borderColor: props.colors.border,
			padding: props.padded ? 12 : 0
		}));
		insert(__nsh_hv13, () => props.children);
		return __nsh_hv13;
	})();
}

//#endregion
//#region state.ts
/**
* The Manager's mirror of what the host pushes into the page. `manager.bridge`
* fills it from the Engine (`/v1/health`, `/v1/info`, `/v1/rpc`); without the
* host — `nsh dev`, `nsh test`, a browser — `demoState` keeps every page
* readable instead of blank.
*/
const demoState = {
	engine: {
		status: "running",
		version: "0.10.26",
		channel: "production",
		port: 47321
	},
	client: { name: "Этот компьютер" },
	product: { bundleId: "computer.mundus.app" },
	sync: {
		running: true,
		incoming: [],
		peers: [{
			id: "desktop",
			name: "Мастерская",
			status: "online",
			platform: "windows",
			current: false
		}, {
			id: "phone",
			name: "Pixel 9",
			status: "offline",
			platform: "android",
			current: false
		}]
	},
	activity: {
		period: "today",
		fromMs: 0,
		toMs: 0,
		activeMs: 1269e4,
		idleMs: 246e4,
		apps: [
			{
				id: "app-vscode",
				name: "Visual Studio Code",
				activeMs: 576e4,
				idleMs: 9e5
			},
			{
				id: "app-figma",
				name: "Figma",
				activeMs: 246e4,
				idleMs: 6e5
			},
			{
				id: "app-ghostty",
				name: "Ghostty",
				activeMs: 228e4,
				idleMs: 24e4
			},
			{
				id: "app-browser",
				name: "Браузер",
				activeMs: 219e4,
				idleMs: 72e4
			}
		]
	},
	storage: {
		dataDir: "C:\\Users\\you\\AppData\\Roaming\\Mundus",
		size: "1.8 ГБ",
		parts: []
	},
	backups: [{
		id: "ark.db.backup-2026-11-07-201738",
		size: "3.9 МБ",
		modified: 1794082659398
	}, {
		id: "ark.db.backup-2026-11-04-151322",
		size: "475 КБ",
		modified: 1793805202952
	}],
	updates: {
		state: "available",
		currentVersion: "0.10.26",
		newVersion: "0.10.27",
		channel: "production",
		canInstall: false,
		installSupported: true,
		percent: 0,
		deferred: false
	},
	settings: {
		autostart: true,
		telemetry: false,
		autoCrashReport: true,
		updateChannel: "stable",
		backupRetentionCount: 7
	}
};
/**
* Whether the host has answered a page's own key at least once. Without a host
* (the demo, the tests) there is nothing to wait for, so everything reads as
* answered; a host always sends `read`, and it starts empty.
*/
function isRead(state, key) {
	if (!state.read) return true;
	return state.read[key] === true;
}
function statusLabel(status) {
	switch (status) {
		case "running": return "Работает";
		case "starting": return "Запускается";
		case "stopping": return "Останавливается";
		case "stopped": return "Остановлен";
		default: return "Нет связи";
	}
}
/** Milliseconds as a person reads them: hours and minutes, and seconds only
* when there is nothing bigger to say. */
function duration(milliseconds) {
	const total = Math.max(0, Math.round(milliseconds / 1e3));
	const hours = Math.floor(total / 3600);
	const minutes = Math.floor(total % 3600 / 60);
	if (hours) return minutes ? `${hours} ч ${minutes} мин` : `${hours} ч`;
	if (minutes) return `${minutes} мин`;
	return `${total} с`;
}
/**
* The product version, as the Engine reports it. The Manager's crate version is
* its own business and never stands in for it: with the Engine down the pages
* show no version rather than a wrong one.
*/
function productVersion(state) {
	return state.engine.status === "running" ? state.engine.version : "";
}
/** The drilldown the bridge last answered: one app's stretches, or nothing
* while the page has not asked. */
const activityDetail = signal(null);

//#endregion
//#region kit.tsx
/**
* The controls every page draws the same way, at Atlas's own numbers: a
* button is a bordered 13-point box, a group is a rounded-xl card of 13/500
* rows with 16-point side padding, a section title is 12/600, a switch sits in
* a 45×29 box. Copied from Atlas's `kit.tsx` / `settings.tsx` so the two
* apps read as one; the palette stays the Manager's own.
*/
/** The interface's body size; Atlas reads it from a signal, we keep one. */
const UI = 13;
/** A pressable label: a bordered box that takes the accent when selected. */
function Button(props) {
	return (() => {
		const __nsh_hv0 = element("view");
		bindProp(__nsh_hv0, "onPress", () => props.disabled ? void 0 : props.onPress);
		prop(__nsh_hv0, "role", "button");
		bindProp(__nsh_hv0, "accessibilityLabel", () => props.primary ? props.label : void 0);
		bindProp(__nsh_hv0, "accessibilityState", () => ({
			selected: !!props.selected,
			disabled: !!props.disabled
		}));
		prop(__nsh_hv0, "class", "rounded-md border px-3 py-2");
		bindProp(__nsh_hv0, "style", () => ({
			backgroundColor: props.selected ? props.colors.card : props.colors.background,
			borderColor: props.selected ? props.colors.accent : props.colors.border,
			opacity: props.disabled ? .5 : 1,
			...props.style
		}));
		const __nsh_hv1 = element("text");
		bindProp(__nsh_hv1, "style", () => ({
			fontSize: UI,
			fontWeight: props.primary ? 600 : 400,
			color: props.textColor ?? (props.selected ? props.colors.foreground : props.colors.muted)
		}));
		insert(__nsh_hv1, () => props.label);
		append(__nsh_hv0, __nsh_hv1);
		return __nsh_hv0;
	})();
}
/** The quiet line that names a group of rows. */
function SectionTitle(props) {
	return (() => {
		const __nsh_hv7 = element("text");
		bindProp(__nsh_hv7, "style", () => ({
			marginBottom: 12,
			color: props.colors.foreground,
			fontSize: 12,
			fontWeight: 600,
			lineHeight: 19
		}));
		insert(__nsh_hv7, () => props.children);
		return __nsh_hv7;
	})();
}
/** A titled group of rows: the rounded card a settings page is built from. */
function SettingsSection(props) {
	return (() => {
		const __nsh_hv8 = element("view");
		prop(__nsh_hv8, "style", { marginBottom: 22 });
		const __nsh_hv10 = element("view");
		prop(__nsh_hv10, "class", "rounded-xl border overflow-hidden");
		bindProp(__nsh_hv10, "style", () => ({
			backgroundColor: props.colors.card,
			borderColor: props.colors.border
		}));
		insert(__nsh_hv10, () => props.children);
		append(__nsh_hv8, __nsh_hv10);
		insert(__nsh_hv8, [() => props.title ? component(SectionTitle, {
			get colors() {
				return props.colors;
			},
			get children() {
				return props.title;
			}
		}) : null, () => props.note ? (() => {
			const __nsh_hv9 = element("text");
			bindProp(__nsh_hv9, "style", () => ({
				marginBottom: 8,
				color: props.colors.muted,
				fontSize: 12,
				lineHeight: 17
			}));
			insert(__nsh_hv9, () => props.note);
			return __nsh_hv9;
		})() : null], __nsh_hv10);
		return __nsh_hv8;
	})();
}
/**
* One line of a group: a label, an optional description, and the control on
* the right. `first` drops the divider the row above would draw.
*/
function SettingsRow(props) {
	const colors = props.colors;
	const body = (() => {
		const __nsh_hv11 = element("view");
		prop(__nsh_hv11, "class", "flex-row items-center");
		bindProp(__nsh_hv11, "style", () => ({
			gap: 16,
			paddingHorizontal: props.flush ? 0 : 16,
			paddingTop: 13,
			paddingBottom: 13,
			borderTopWidth: props.first ? 0 : 1,
			borderColor: colors.border
		}));
		const __nsh_hv12 = element("view");
		prop(__nsh_hv12, "class", "min-w-0 flex-1");
		const __nsh_hv13 = element("text");
		bindProp(__nsh_hv13, "style", () => ({
			color: colors.foreground,
			fontSize: UI,
			fontWeight: 500,
			lineHeight: 20
		}));
		insert(__nsh_hv13, () => props.title);
		append(__nsh_hv12, __nsh_hv13);
		insert(__nsh_hv12, () => props.description ? (() => {
			const __nsh_hv14 = element("text");
			bindProp(__nsh_hv14, "style", () => ({
				color: colors.muted,
				fontSize: 12,
				lineHeight: 17,
				marginTop: 3
			}));
			insert(__nsh_hv14, () => props.description);
			return __nsh_hv14;
		})() : null);
		append(__nsh_hv11, __nsh_hv12);
		insert(__nsh_hv11, () => props.leading, __nsh_hv12);
		insert(__nsh_hv11, () => props.children);
		return __nsh_hv11;
	})();
	if (!props.onPress) return body;
	return (() => {
		const __nsh_hv15 = element("view");
		bindProp(__nsh_hv15, "onPress", () => props.onPress);
		prop(__nsh_hv15, "role", "button");
		bindProp(__nsh_hv15, "accessibilityLabel", () => props.title);
		bindProp(__nsh_hv15, "hoverStyle", () => ({ backgroundColor: colors.raised }));
		prop(__nsh_hv15, "style", {
			cursor: "pointer",
			borderRadius: 10
		});
		insert(__nsh_hv15, body);
		return __nsh_hv15;
	})();
}
/** A switch in Atlas's 45×29 box (the host's own toggle inside). */
function Toggle(props) {
	return (() => {
		const __nsh_hv16 = element("view");
		prop(__nsh_hv16, "class", "shrink-0 items-center justify-center");
		prop(__nsh_hv16, "style", {
			width: 45,
			height: 29
		});
		insert(__nsh_hv16, component(Switch, {
			get value() {
				return props.on;
			},
			get colors() {
				return props.colors;
			},
			onChange: () => props.onPress(),
			get accessibilityLabel() {
				return props.label;
			}
		}));
		return __nsh_hv16;
	})();
}

//#endregion
//#region modal.tsx
/**
* The one modal shell of the Manager, at Atlas's Dialog: a dimmed page, a
* 440-point card rounded-xl with a 14-point title. The backdrop is the card's
* sibling, not its ancestor — a press inside the card must not close it.
*/
function Modal(props) {
	return (() => {
		const __nsh_hv0 = element("view");
		prop(__nsh_hv0, "class", "absolute inset-0 items-center justify-center bg-[#00000080] px-4");
		const __nsh_hv1 = element("view");
		bindProp(__nsh_hv1, "onPress", () => props.onDismiss);
		prop(__nsh_hv1, "accessibilityLabel", "Закрыть окно");
		prop(__nsh_hv1, "role", "button");
		prop(__nsh_hv1, "class", "absolute inset-0");
		const __nsh_hv2 = element("view");
		prop(__nsh_hv2, "class", "z-10 w-full rounded-xl border p-4");
		bindProp(__nsh_hv2, "style", () => ({
			maxWidth: props.width ?? 440,
			borderColor: props.colors.border,
			backgroundColor: props.colors.card
		}));
		const __nsh_hv3 = element("text");
		prop(__nsh_hv3, "class", "mb-3 text-[14px]");
		bindProp(__nsh_hv3, "style", () => ({ color: props.colors.foreground }));
		insert(__nsh_hv3, () => props.title);
		const __nsh_hv4 = element("view");
		prop(__nsh_hv4, "style", { gap: 10 });
		insert(__nsh_hv4, () => props.children);
		append(__nsh_hv2, __nsh_hv3);
		append(__nsh_hv2, __nsh_hv4);
		insert(__nsh_hv2, () => props.footer ? (() => {
			const __nsh_hv5 = element("view");
			prop(__nsh_hv5, "class", "mt-4 flex-row items-center justify-end");
			prop(__nsh_hv5, "style", { gap: 12 });
			insert(__nsh_hv5, () => props.footer);
			return __nsh_hv5;
		})() : null);
		append(__nsh_hv0, __nsh_hv1);
		append(__nsh_hv0, __nsh_hv2);
		return __nsh_hv0;
	})();
}
/** A sentence in a modal: the question the user is answering. */
function note(colors, text) {
	return (() => {
		const __nsh_hv6 = element("text");
		prop(__nsh_hv6, "class", "text-[12px] leading-[18px]");
		bindProp(__nsh_hv6, "style", () => ({ color: colors.muted }));
		insert(__nsh_hv6, text);
		return __nsh_hv6;
	})();
}
function Cancel(props) {
	return component(Button, {
		get colors() {
			return props.colors;
		},
		get label() {
			return props.label ?? "Отмена";
		},
		get onPress() {
			return props.onPress;
		}
	});
}
function Confirm(props) {
	return component(Button, {
		get colors() {
			return props.colors;
		},
		primary: true,
		get selected() {
			return props.tone !== "danger";
		},
		get label() {
			return props.label;
		},
		get onPress() {
			return props.onPress;
		},
		get textColor() {
			return props.tone === "danger" ? props.colors.danger : void 0;
		},
		get style() {
			return props.tone === "danger" ? { borderColor: props.colors.danger } : void 0;
		}
	});
}

//#endregion
//#region report.tsx
/** How much log the report carries. The Engine reads the window itself, so the
* page only names one of these. */
const WINDOWS = [
	{
		value: "1h",
		label: "1 час"
	},
	{
		value: "3h",
		label: "3 часа"
	},
	{
		value: "24h",
		label: "24 часа"
	}
];
/** The report being written. The window has one such dialog, so its fields
* live beside it, like the other modals of the shell. */
const kind = signal(null);
const headline = signal("");
const body = signal("");
const logWindow = signal("3h");
/** Opens the dialog empty: nothing of the previous report survives it. */
function openReport(next) {
	kind.set(next);
	headline.set("");
	body.set("");
	logWindow.set("3h");
}
/**
* «Сообщить об ошибке» / «Предложить идею». The page sends text only — the
* Engine attaches the logs, the version and the system — and the answer comes
* back as `state.report`: the ticket it filed, or why it could not.
*/
function ReportDialog(props) {
	const kindNow = kind();
	if (!kindNow) return null;
	const sending = props.report?.state === "sending";
	const done = props.report?.state === "done" ? props.report : null;
	const failed = props.report?.state === "failed" ? props.report : null;
	const close = () => {
		kind.set(null);
		props.onCommand("report.dismiss");
	};
	const send = () => {
		if (sending || !headline().trim()) return;
		props.onCommand("report.submit", {
			kind: kindNow,
			title: headline(),
			description: body(),
			window: logWindow()
		});
	};
	return component(Modal, {
		title: done ? "Отчёт отправлен" : failed ? "Отчёт не отправился" : kindNow === "bug" ? "Сообщить об ошибке" : "Предложить идею",
		get colors() {
			return props.colors;
		},
		onDismiss: close,
		get footer() {
			return sending ? component(PillButton, {
				get colors() {
					return props.colors;
				},
				label: "Отправляем…",
				disabled: true,
				onPress: send
			}) : done ? component(Confirm, {
				get colors() {
					return props.colors;
				},
				label: "Готово",
				onPress: close
			}) : failed ? [component(Cancel, {
				get colors() {
					return props.colors;
				},
				onPress: close
			}), component(Confirm, {
				get colors() {
					return props.colors;
				},
				label: "Повторить",
				onPress: send
			})] : [component(Cancel, {
				get colors() {
					return props.colors;
				},
				onPress: close
			}), component(PillButton, {
				get colors() {
					return props.colors;
				},
				tone: "accent",
				label: "Отправить",
				get disabled() {
					return !headline().trim();
				},
				onPress: send
			})];
		},
		get children() {
			return done ? [() => note(props.colors, `Заведён тикет ${done.identifier}.`), (() => {
				const __nsh_hv0 = element("text");
				prop(__nsh_hv0, "class", "text-[12px] leading-[18px]");
				bindProp(__nsh_hv0, "style", () => ({ color: props.colors.accent }));
				insert(__nsh_hv0, () => done.url);
				return __nsh_hv0;
			})()] : failed ? note(props.colors, failed.error) : sending ? note(props.colors, "Движок собирает логи и отправляет отчёт…") : [
				component(TextInput, {
					get colors() {
						return props.colors;
					},
					get value() {
						return headline();
					},
					placeholder: kindNow === "bug" ? "Коротко: что случилось" : "Коротко: чего не хватает",
					accessibilityLabel: "Заголовок",
					onChange: (value) => headline.set(value)
				}),
				(() => {
					const __nsh_hv1 = element("input");
					bindProp(__nsh_hv1, "value", () => body());
					prop(__nsh_hv1, "multiline", true);
					prop(__nsh_hv1, "maxLength", 2e3);
					prop(__nsh_hv1, "placeholder", "Что вы делали, что ожидали и что получилось");
					prop(__nsh_hv1, "accessibilityLabel", "Описание");
					prop(__nsh_hv1, "onChange", (event) => body.set(event.value));
					prop(__nsh_hv1, "class", "h-20 rounded-[10px] px-2.5 py-2 text-[13px]");
					bindProp(__nsh_hv1, "style", () => ({
						backgroundColor: props.colors.input ?? props.colors.raised,
						color: props.colors.foreground
					}));
					return __nsh_hv1;
				})(),
				(() => {
					const __nsh_hv2 = element("view");
					prop(__nsh_hv2, "class", "flex-row items-center");
					prop(__nsh_hv2, "style", { gap: 8 });
					const __nsh_hv3 = element("text");
					prop(__nsh_hv3, "class", "text-[12px]");
					bindProp(__nsh_hv3, "style", () => ({ color: props.colors.muted }));
					const __nsh_hv4 = text("Логи за");
					append(__nsh_hv3, __nsh_hv4);
					append(__nsh_hv2, __nsh_hv3);
					insert(__nsh_hv2, () => WINDOWS.map((option) => component(PillButton, {
						get key() {
							return option.value;
						},
						get colors() {
							return props.colors;
						},
						get label() {
							return option.label;
						},
						get tone() {
							return logWindow() === option.value ? "accent" : "neutral";
						},
						onPress: () => logWindow.set(option.value)
					})));
					return __nsh_hv2;
				})(),
				() => note(props.colors, "Движок приложит логи за это время, версию и систему. Ни имени, ни путей в отчёте нет.")
			];
		}
	});
}

//#endregion
//#region pages/updates.tsx
/** The update card's one button: check, download, or install. Nothing is
* downloaded without this press.
*
* A plain function, not a component: the host compares a child component's props
* by identity, and the Engine patches one state object in place — a component
* boundary here would keep the first button on screen after the state moved. */
function updateAction(props) {
	const { updates } = props;
	if (updates.percent > 0 && updates.percent < 100) return (() => {
		const __nsh_hv0 = element("text");
		bindProp(__nsh_hv0, "style", () => ({
			fontSize: 12.5,
			color: props.colors.muted
		}));
		insert(__nsh_hv0, () => `${Math.round(updates.percent)}%`);
		return __nsh_hv0;
	})();
	if (updates.canInstall) return (() => {
		const __nsh_hv1 = element("view");
		prop(__nsh_hv1, "onPress", () => props.onCommand("updates.install"));
		prop(__nsh_hv1, "role", "button");
		prop(__nsh_hv1, "accessibilityLabel", "Установить");
		prop(__nsh_hv1, "hoverStyle", { opacity: .9 });
		prop(__nsh_hv1, "class", "items-center justify-center rounded-full");
		bindProp(__nsh_hv1, "style", () => ({
			paddingLeft: 8,
			paddingRight: 8,
			paddingTop: 4,
			paddingBottom: 4,
			backgroundColor: props.colors.success
		}));
		const __nsh_hv2 = element("text");
		bindProp(__nsh_hv2, "style", () => ({
			fontSize: 13,
			lineHeight: 15,
			fontWeight: "500",
			color: props.colors.background
		}));
		const __nsh_hv3 = text("Установить");
		append(__nsh_hv2, __nsh_hv3);
		append(__nsh_hv1, __nsh_hv2);
		return __nsh_hv1;
	})();
	if (updates.newVersion) return component(PillButton, {
		get colors() {
			return props.colors;
		},
		tone: "accent",
		label: "Скачать",
		onPress: () => props.onCommand("updates.download")
	});
	return component(PillButton, {
		get colors() {
			return props.colors;
		},
		label: "Проверить",
		onPress: () => props.onCommand("updates.check")
	});
}

//#endregion
//#region pages/server.tsx
/** The page of the reference: what the Engine is doing right now. */
function ServerPage(props) {
	const state = () => props.state();
	const code = state().sync.ownCode;
	const engineRunning = () => state().engine.status === "running";
	const releaseWaiting = () => {
		const updates = state().updates;
		return updates.canInstall || !!updates.newVersion || updates.percent > 0 && updates.percent < 100;
	};
	const lead = (name) => component(Icon, {
		name,
		size: 16,
		get color() {
			return props.colors.muted;
		}
	});
	return component(Page, {
		get colors() {
			return props.colors;
		},
		title: "Сервер",
		hint: "Движок Mundus и подключение к нему",
		get children() {
			return [
				component(SettingsSection, {
					get colors() {
						return props.colors;
					},
					get children() {
						return [component(SettingsRow, {
							get colors() {
								return props.colors;
							},
							first: true,
							get title() {
								return productVersion(state()) ? `Mundus ${productVersion(state())}` : "Mundus";
							},
							get description() {
								return productVersion(state()) ? `${statusLabel(state().engine.status)} · канал ${state().engine.channel}` : statusLabel(state().engine.status);
							},
							get children() {
								return (() => {
									const __nsh_hv0 = element("view");
									prop(__nsh_hv0, "class", "flex-row items-center");
									prop(__nsh_hv0, "style", { gap: 8 });
									insert(__nsh_hv0, [component(Button, {
										get colors() {
											return props.colors;
										},
										primary: true,
										get selected() {
											return !engineRunning();
										},
										get label() {
											return engineRunning() ? "Остановить" : "Запустить";
										},
										onPress: () => props.onCommand(engineRunning() ? "server.stop" : "server.start"),
										get textColor() {
											return engineRunning() ? props.colors.danger : void 0;
										},
										get style() {
											return engineRunning() ? { borderColor: props.colors.danger } : void 0;
										}
									}), () => releaseWaiting() ? updateAction({
										...props,
										updates: state().updates
									}) : void 0]);
									return __nsh_hv0;
								})();
							}
						}), component(SettingsRow, {
							get colors() {
								return props.colors;
							},
							title: "Запуск при входе",
							get children() {
								return component(Toggle, {
									get colors() {
										return props.colors;
									},
									label: "Запуск при входе",
									get on() {
										return state().settings.autostart;
									},
									onPress: () => props.onCommand("settings.autostart", { value: !state().settings.autostart })
								});
							}
						})];
					}
				}),
				component(SettingsSection, {
					get colors() {
						return props.colors;
					},
					title: "Коннектор",
					get children() {
						return [
							component(SettingsRow, {
								get colors() {
									return props.colors;
								},
								first: true,
								get leading() {
									return lead("globe");
								},
								title: "Подключить другие устройства",
								get description() {
									return state().sync.running ? "Синхронизация включена" : "Синхронизация выключена";
								},
								get children() {
									return component(Button, {
										get colors() {
											return props.colors;
										},
										primary: true,
										selected: true,
										label: "Подключить",
										onPress: () => props.onCommand("connect.open")
									});
								}
							}),
							component(SettingsRow, {
								get colors() {
									return props.colors;
								},
								get leading() {
									return lead("key");
								},
								title: "Код этого компьютера",
								description: code ? "Введите его на другом устройстве" : "Покажите код тому, кого подключаете",
								get children() {
									return component(Button, {
										get colors() {
											return props.colors;
										},
										label: code ? "Скрыть" : "Показать",
										onPress: () => props.onCommand(code ? "pairing.hide" : "pairing.code")
									});
								}
							}),
							() => code ? component(SettingsRow, {
								get colors() {
									return props.colors;
								},
								flush: true,
								title: "Код",
								get children() {
									return (() => {
										const __nsh_hv1 = element("text");
										bindProp(__nsh_hv1, "style", () => ({
											fontSize: 12,
											color: props.colors.muted
										}));
										insert(__nsh_hv1, code);
										return __nsh_hv1;
									})();
								}
							}) : null,
							component(SettingsRow, {
								get colors() {
									return props.colors;
								},
								get leading() {
									return lead("monitor");
								},
								title: "Девайсов подключено",
								get description() {
									return state().sync.peers.length ? `${state().sync.peers.length} в списке` : "Пока ни одного";
								},
								get children() {
									return component(Button, {
										get colors() {
											return props.colors;
										},
										label: "Открыть",
										onPress: () => props.onCommand("route", { route: "devices" })
									});
								}
							})
						];
					}
				}),
				component(SettingsSection, {
					get colors() {
						return props.colors;
					},
					title: "Компьютер",
					get children() {
						return component(SettingsRow, {
							get colors() {
								return props.colors;
							},
							first: true,
							title: "Имя",
							get children() {
								return (() => {
									const __nsh_hv2 = element("text");
									bindProp(__nsh_hv2, "style", () => ({
										fontSize: 13,
										color: props.colors.foreground
									}));
									insert(__nsh_hv2, () => state().client.name);
									return __nsh_hv2;
								})();
							}
						});
					}
				})
			];
		}
	});
}

//#endregion
//#region pages/system.tsx
function PreferencesPage(props) {
	const state = () => props.state();
	const toggle = (label, value, command, description, first) => component(SettingsRow, {
		get colors() {
			return props.colors;
		},
		title: label,
		description,
		first,
		get children() {
			return component(Toggle, {
				get colors() {
					return props.colors;
				},
				label,
				on: value,
				onPress: () => props.onCommand(command, { value: !value })
			});
		}
	});
	return component(Page, {
		get colors() {
			return props.colors;
		},
		title: "Настройки",
		hint: "Запуск, обновления и помощь",
		get children() {
			return [component(SettingsSection, {
				get colors() {
					return props.colors;
				},
				title: "Общие",
				get children() {
					return [
						() => toggle("Запуск при входе", state().settings.autostart, "settings.autostart", "Движок стартует сам при входе, без Manager", true),
						() => toggle("Телеметрия", state().settings.telemetry, "settings.telemetry", "Общая статистика использования Engine"),
						() => toggle("Отчёты о сбоях", state().settings.autoCrashReport, "settings.autoCrashReport", "Если Движок упал при запуске, отчёт уйдёт сам — без вашего участия"),
						() => toggle("Ночные сборки", state().settings.updateChannel === "nightly", "settings.updateChannel", "Кроме стабильных выпусков ставить nightly: новые версии раньше, но это пробные сборки")
					];
				}
			}), component(SettingsSection, {
				get colors() {
					return props.colors;
				},
				title: "Помощь",
				get children() {
					return [component(SettingsRow, {
						get colors() {
							return props.colors;
						},
						first: true,
						title: "Сообщить об ошибке",
						description: "Движок приложит свои логи за последние часы и заведёт тикет",
						onPress: () => props.onCommand("report.open", { kind: "bug" })
					}), component(SettingsRow, {
						get colors() {
							return props.colors;
						},
						title: "Предложить идею",
						description: "Чего не хватает — с логами за выбранное окно",
						onPress: () => props.onCommand("report.open", { kind: "feature" })
					})];
				}
			})];
		}
	});
}

//#endregion
//#region pages/activity.tsx
/**
* Время в приложениях. The Engine keeps usage as compact spans of one UTC day
* and answers them paged (`usage.timeline`); this page asks for the local range
* it wants, and the Manager clips that range exactly, so a span that started
* before local midnight counts for the part inside it. Idle time is the Engine's
* own flag, shown apart: a window left in front while the person is away is not
* time in the app.
*/
const PERIODS = [
	{
		id: "today",
		label: "Сегодня"
	},
	{
		id: "week",
		label: "7 дней"
	},
	{
		id: "month",
		label: "30 дней"
	}
];
/** The period the person picked. Module-level, because the page is rebuilt
* every time the sidebar comes back to it and the choice is not a page's state
* it should lose. */
const chosen = signal("today");
/** The application whose stretches are open, if any. */
const expanded = signal("");
/** How many stretches one drilldown draws before it stops listing them. */
const INTERVALS_SHOWN = 60;
/**
* The local range of one period: midnight of the first local day, to now. The
* calendar question — which day is today, where midnight was — belongs to the
* page's `Date`, and the Engine only knows UTC days.
*/
function rangeFor(period) {
	const now = /* @__PURE__ */ new Date();
	const start = new Date(now.getFullYear(), now.getMonth(), now.getDate());
	const back = period === "week" ? 6 : period === "month" ? 29 : 0;
	if (back) start.setDate(start.getDate() - back);
	return {
		fromMs: start.getTime(),
		toMs: now.getTime()
	};
}
function clock(milliseconds) {
	const date = new Date(milliseconds);
	return `${String(date.getHours()).padStart(2, "0")}:${String(date.getMinutes()).padStart(2, "0")}`;
}
function shortDate(milliseconds) {
	const date = new Date(milliseconds);
	return `${String(date.getDate()).padStart(2, "0")}.${String(date.getMonth() + 1).padStart(2, "0")}`;
}
/** The line under the total: what exactly was read. Without an answer yet the
* page's own range stands in, so the line names the period being read instead
* of saying nothing. */
function rangeLabel(period, fromMs, toMs) {
	const range = fromMs && toMs ? {
		fromMs,
		toMs
	} : rangeFor(period);
	if (period === "today") return `сегодня, ${clock(range.fromMs)} – ${clock(range.toMs)}`;
	return `${shortDate(range.fromMs)} – ${shortDate(range.toMs)}`;
}
function share(app, total) {
	if (!total) return "";
	return `${Math.round(app.activeMs / total * 100)}%`;
}
function IntervalLine(props) {
	const length = props.interval.endMs - props.interval.startMs;
	const start = props.interval.startMs, end = props.interval.endMs;
	const ending = shortDate(start) === shortDate(end) ? clock(end) : shortDate(end) + " " + clock(end);
	const span = shortDate(start) + "  " + clock(start) + " – " + ending;
	return (() => {
		const __nsh_hv0 = element("view");
		prop(__nsh_hv0, "class", "flex-row items-center");
		prop(__nsh_hv0, "style", {
			gap: 8,
			paddingVertical: 2
		});
		const __nsh_hv1 = element("text");
		prop(__nsh_hv1, "class", "font-mono");
		bindProp(__nsh_hv1, "style", () => ({
			fontSize: 12,
			color: props.colors.foreground
		}));
		insert(__nsh_hv1, span);
		const __nsh_hv2 = element("text");
		bindProp(__nsh_hv2, "style", () => ({
			fontSize: 12,
			color: props.colors.muted
		}));
		insert(__nsh_hv2, () => props.interval.idle ? `простой · ${duration(length)}` : duration(length));
		append(__nsh_hv0, __nsh_hv1);
		append(__nsh_hv0, __nsh_hv2);
		return __nsh_hv0;
	})();
}
function Intervals(props) {
	const detail = () => activityDetail();
	const mine = () => detail()?.id === props.app.id ? detail().intervals : null;
	return (() => {
		const __nsh_hv3 = element("view");
		prop(__nsh_hv3, "style", {
			paddingLeft: 12,
			paddingRight: 12,
			paddingBottom: 10
		});
		insert(__nsh_hv3, [
			() => !mine()?.length ? (() => {
				const __nsh_hv4 = element("text");
				bindProp(__nsh_hv4, "style", () => ({
					fontSize: 12,
					color: props.colors.muted
				}));
				insert(__nsh_hv4, () => mine() ? "Интервалов нет" : "Читаем интервалы…");
				return __nsh_hv4;
			})() : null,
			() => mine()?.slice(0, INTERVALS_SHOWN).map((interval, index) => component(IntervalLine, {
				get key() {
					return `${interval.startMs}-${index}`;
				},
				interval,
				get colors() {
					return props.colors;
				}
			})),
			() => (mine()?.length ?? 0) > INTERVALS_SHOWN ? (() => {
				const __nsh_hv5 = element("text");
				bindProp(__nsh_hv5, "style", () => ({
					fontSize: 12,
					color: props.colors.muted
				}));
				insert(__nsh_hv5, () => `…и ещё ${(mine()?.length ?? 0) - INTERVALS_SHOWN}`);
				return __nsh_hv5;
			})() : null
		]);
		return __nsh_hv3;
	})();
}
function PeriodButton(props) {
	const press = () => props.pick(props.period.id);
	return (() => {
		const __nsh_hv6 = element("view");
		insert(__nsh_hv6, () => chosen() === props.period.id ? component(PillButton, {
			get colors() {
				return props.colors;
			},
			tone: "accent",
			get label() {
				return props.period.label;
			},
			onPress: press
		}) : component(PillButton, {
			get colors() {
				return props.colors;
			},
			get label() {
				return props.period.label;
			},
			onPress: press
		}));
		return __nsh_hv6;
	})();
}
function ActivityPage(props) {
	const activity = () => props.state().activity;
	const apps = () => activity().apps;
	const total = () => activity().activeMs + activity().idleMs;
	/** The spans of a month are summed before the page shows a number, so the
	* first read of a period takes a moment: a skeleton meanwhile, never
	* «нечего показать». */
	const cold = () => !isRead(props.state(), "activity");
	const load = (period) => {
		const range = rangeFor(period);
		props.onCommand("activity.load", {
			period,
			fromMs: range.fromMs,
			toMs: range.toMs
		});
	};
	effect(() => {
		const period = chosen();
		const range = rangeFor(period);
		props.onCommand("activity.load", {
			period,
			fromMs: range.fromMs,
			toMs: range.toMs
		});
	});
	const pick = (period) => {
		if (period === chosen()) return;
		expanded.set("");
		activityDetail.set(null);
		chosen.set(period);
	};
	const toggle = (app) => {
		if (expanded() === app.id) {
			expanded.set("");
			return;
		}
		expanded.set(app.id);
		props.onCommand("activity.app", { id: app.id });
	};
	return component(Page, {
		get colors() {
			return props.colors;
		},
		title: "Активность",
		get children() {
			return [(() => {
				const __nsh_hv7 = element("view");
				prop(__nsh_hv7, "class", "flex-row items-center");
				prop(__nsh_hv7, "style", { gap: 8 });
				insert(__nsh_hv7, () => PERIODS.map((period) => component(PeriodButton, {
					get colors() {
						return props.colors;
					},
					period,
					pick
				})));
				return __nsh_hv7;
			})(), () => activity().error ? component(Card, {
				get colors() {
					return props.colors;
				},
				padded: true,
				get children() {
					return (() => {
						const __nsh_hv8 = element("view");
						prop(__nsh_hv8, "style", { gap: 8 });
						const __nsh_hv9 = element("text");
						bindProp(__nsh_hv9, "style", () => ({
							fontSize: 13,
							fontWeight: "600",
							color: props.colors.foreground
						}));
						const __nsh_hv10 = text("Активность не прочитана");
						append(__nsh_hv9, __nsh_hv10);
						const __nsh_hv11 = element("text");
						bindProp(__nsh_hv11, "style", () => ({
							fontSize: 12,
							lineHeight: 17,
							color: props.colors.muted
						}));
						insert(__nsh_hv11, () => activity().error);
						const __nsh_hv12 = element("view");
						prop(__nsh_hv12, "class", "flex-row");
						prop(__nsh_hv12, "style", { gap: 8 });
						insert(__nsh_hv12, component(PillButton, {
							get colors() {
								return props.colors;
							},
							tone: "accent",
							label: "Повторить",
							onPress: () => load(chosen())
						}));
						append(__nsh_hv8, __nsh_hv9);
						append(__nsh_hv8, __nsh_hv11);
						append(__nsh_hv8, __nsh_hv12);
						return __nsh_hv8;
					})();
				}
			}) : component(Pending, {
				get cold() {
					return cold();
				},
				get colors() {
					return props.colors;
				},
				rows: 3,
				get children() {
					return [(() => {
						const __nsh_hv13 = element("view");
						insert(__nsh_hv13, [component(SectionLabel, {
							get colors() {
								return props.colors;
							},
							get children() {
								return "За период";
							}
						}), component(Card, {
							get colors() {
								return props.colors;
							},
							padded: true,
							get children() {
								return (() => {
									const __nsh_hv14 = element("view");
									prop(__nsh_hv14, "style", { gap: 4 });
									const __nsh_hv15 = element("text");
									bindProp(__nsh_hv15, "style", () => ({
										fontSize: 28,
										lineHeight: 34,
										fontWeight: "600",
										color: props.colors.foreground
									}));
									insert(__nsh_hv15, () => duration(activity().activeMs));
									const __nsh_hv16 = element("text");
									bindProp(__nsh_hv16, "style", () => ({
										fontSize: 12,
										lineHeight: 16,
										color: props.colors.muted
									}));
									insert(__nsh_hv16, () => `активно · простой ${duration(activity().idleMs)}`);
									const __nsh_hv17 = element("text");
									bindProp(__nsh_hv17, "style", () => ({
										fontSize: 11.5,
										lineHeight: 16,
										color: props.colors.muted
									}));
									insert(__nsh_hv17, () => rangeLabel(chosen(), activity().fromMs, activity().toMs));
									append(__nsh_hv14, __nsh_hv15);
									append(__nsh_hv14, __nsh_hv16);
									append(__nsh_hv14, __nsh_hv17);
									return __nsh_hv14;
								})();
							}
						})]);
						return __nsh_hv13;
					})(), (() => {
						const __nsh_hv18 = element("view");
						insert(__nsh_hv18, [component(SectionLabel, {
							get colors() {
								return props.colors;
							},
							get right() {
								return activity().warning ? (() => {
									const __nsh_hv19 = element("text");
									bindProp(__nsh_hv19, "style", () => ({
										fontSize: 12,
										color: props.colors.muted
									}));
									insert(__nsh_hv19, () => activity().warning);
									return __nsh_hv19;
								})() : null;
							},
							get children() {
								return "Приложения";
							}
						}), component(Card, {
							get colors() {
								return props.colors;
							},
							get children() {
								return apps().length ? apps().map((app, index) => (() => {
									const __nsh_hv20 = element("view");
									bindProp(__nsh_hv20, "key", () => app.id);
									insert(__nsh_hv20, [component(CardRow, {
										get colors() {
											return props.colors;
										},
										get title() {
											return app.name;
										},
										get subtitle() {
											return `${duration(app.activeMs)} активно · простой ${duration(app.idleMs)}`;
										},
										onPress: () => toggle(app),
										get last() {
											return index === apps().length - 1 && expanded() !== app.id;
										},
										get right() {
											return (() => {
												const __nsh_hv21 = element("text");
												bindProp(__nsh_hv21, "style", () => ({
													fontSize: 12,
													color: props.colors.muted
												}));
												insert(__nsh_hv21, () => share(app, activity().activeMs));
												return __nsh_hv21;
											})();
										}
									}), () => expanded() === app.id ? component(Intervals, {
										app,
										get colors() {
											return props.colors;
										}
									}) : null]);
									return __nsh_hv20;
								})()) : component(CardRow, {
									get colors() {
										return props.colors;
									},
									icon: "pulse",
									get iconFill() {
										return props.colors.raised;
									},
									get accent() {
										return props.colors.muted;
									},
									title: "Пока нечего показать",
									get subtitle() {
										return total() ? "Ни одно приложение не было в фокусе" : "Учёт активности выключен или пуст";
									},
									last: true
								});
							}
						})]);
						return __nsh_hv18;
					})()];
				}
			})];
		}
	});
}

//#endregion
//#region pages/storage.tsx
/**
* The storage overview of the old Manager: one bar, one row per part, and a
* press that opens a part to show what is inside it. The bar is the page's
* index — the same colour marks a segment and its row.
*/
/** One colour per part, as the old Manager had them. Stable by id, so a part
* keeps its colour when the sizes move. */
function partColor(id) {
	switch (id) {
		case "database":
		case "objects": return "#f09c0e";
		case "backups":
		case "sqlite_reserved":
		case "free_pages": return "#d9b852";
		case "types": return "#9b87db";
		case "packages":
		case "sync": return "#659bc8";
		case "updates": return "#80ab73";
		case "file_index":
		case "search_index": return "#65b9b0";
		case "app_index":
		case "migrations": return "#b79a7e";
		case "installations":
		case "links": return "#ce8293";
		case "cache":
		case "local_state": return "#88acbe";
		case "logs": return "#a7a7a7";
		case "settings":
		case "integrations": return "#ab9cb8";
		case "runtime_state":
		case "schema": return "#8f9b7a";
		case "usage_tracker": return "#d79067";
		default: return id.startsWith("database_file") ? "#88acbe" : "#89919b";
	}
}
/** When a backup was taken, as a list row reads it. */
function stamp(milliseconds) {
	if (!milliseconds) return "";
	const date = new Date(milliseconds);
	const day = String(date.getDate()).padStart(2, "0");
	const month = String(date.getMonth() + 1).padStart(2, "0");
	const hours = String(date.getHours()).padStart(2, "0");
	const rest = String(date.getMinutes()).padStart(2, "0");
	return `${day}.${month}.${date.getFullYear()} · ${hours}:${rest}`;
}
/** Bytes as a row reads them: a decimal unit and one significance step. */
function sizeText(bytes) {
	const units = [
		"Б",
		"КБ",
		"МБ",
		"ГБ",
		"ТБ"
	];
	let value = bytes;
	let unit = 0;
	while (value >= 1e3 && unit < units.length - 1) {
		value /= 1e3;
		unit += 1;
	}
	if (unit === 0) return `${bytes} Б`;
	return value >= 10 ? `${Math.round(value)} ${units[unit]}` : `${value.toFixed(1)} ${units[unit]}`;
}
/** Biggest first, so the bar leads with what fills the disk. */
function sorted(parts) {
	return [...parts].sort((left, right) => right.bytes - left.bytes);
}
/** The bar's segments. In the database scope the bar shows the database's own
* files instead of the database as one part. */
function segments(parts, databaseOnly) {
	if (!databaseOnly) return sorted(parts);
	const database = parts.find((part) => part.id === "database");
	if (!database) return [];
	const items = (database.detail ?? []).map((item, index) => ({
		...item,
		id: item.id || `database_file_${index}`
	}));
	if (items.length === 0) return [database];
	const attributed = items.reduce((sum, item) => sum + item.bytes, 0);
	const remainder = database.bytes - attributed;
	if (remainder > 0) items.push({
		id: "sqlite_reserved",
		label: "Журнал и резерв SQLite",
		description: "Журнал изменений, память координации и свободные страницы SQLite.",
		bytes: remainder,
		size: sizeText(remainder)
	});
	return sorted(items);
}
const databaseOnly = signal(false);
const openIds = signal([]);
/** The row a clean is waiting on confirmation for, if any. */
const pendingClean = signal(null);
function toggle(id) {
	const open = openIds();
	openIds.set(open.includes(id) ? open.filter((entry) => entry !== id) : [...open, id]);
}
function StoragePage(props) {
	const state = () => props.state();
	const parts = () => segments(state().storage.parts, databaseOnly());
	const total = () => parts().reduce((sum, part) => sum + part.bytes, 0);
	const open = (id) => openIds().includes(id);
	/** The sizes are a walk of the data directory, so they take a moment on the
	* first read of a session: skeleton until then, the real numbers after —
	* exact, never rounded or guessed. */
	const cold = () => !isRead(props.state(), "storage") || !isRead(props.state(), "backups");
	return component(Page, {
		get colors() {
			return props.colors;
		},
		title: "Хранилище",
		hint: "Сколько занимают данные и как их сохранить",
		get children() {
			return [
				(() => {
					const __nsh_hv0 = element("view");
					prop(__nsh_hv0, "class", "flex-row");
					prop(__nsh_hv0, "style", { gap: 8 });
					insert(__nsh_hv0, [component(PillButton, {
						get colors() {
							return props.colors;
						},
						get tone() {
							return databaseOnly() ? void 0 : "accent";
						},
						label: "Все",
						onPress: () => databaseOnly.set(false)
					}), component(PillButton, {
						get colors() {
							return props.colors;
						},
						get tone() {
							return databaseOnly() ? "accent" : void 0;
						},
						label: "База данных",
						onPress: () => databaseOnly.set(true)
					})]);
					return __nsh_hv0;
				})(),
				component(Pending, {
					get cold() {
						return cold();
					},
					get colors() {
						return props.colors;
					},
					rows: 4,
					get children() {
						return [
							component(Card, {
								get colors() {
									return props.colors;
								},
								padded: true,
								get children() {
									return [
										(() => {
											const __nsh_hv1 = element("view");
											prop(__nsh_hv1, "style", {
												gap: 4,
												marginBottom: 12
											});
											const __nsh_hv2 = element("text");
											bindProp(__nsh_hv2, "style", () => ({
												fontSize: 28,
												lineHeight: 34,
												fontWeight: 600,
												color: props.colors.foreground
											}));
											insert(__nsh_hv2, () => sizeText(total()));
											const __nsh_hv3 = element("text");
											bindProp(__nsh_hv3, "style", () => ({
												fontSize: 12,
												lineHeight: 16,
												color: props.colors.muted
											}));
											insert(__nsh_hv3, () => databaseOnly() ? "Содержимое рабочей базы ARK и журнал SQLite" : "Установки, данные и локальные ИИ-модели Mundus");
											append(__nsh_hv1, __nsh_hv2);
											append(__nsh_hv1, __nsh_hv3);
											return __nsh_hv1;
										})(),
										(() => {
											const __nsh_hv4 = element("view");
											prop(__nsh_hv4, "class", "flex-row");
											prop(__nsh_hv4, "style", {
												height: 27,
												gap: 2,
												marginBottom: 14
											});
											insert(__nsh_hv4, () => parts().map((part) => (() => {
												const __nsh_hv5 = element("view");
												bindProp(__nsh_hv5, "key", () => part.id);
												bindProp(__nsh_hv5, "style", () => ({
													flexGrow: total() > 0 ? part.bytes / total() * 100 : 1,
													minWidth: 4,
													height: 27,
													borderRadius: 5,
													backgroundColor: partColor(part.id)
												}));
												prop(__nsh_hv5, "hoverStyle", { opacity: .72 });
												bindProp(__nsh_hv5, "tooltip", () => (() => {
													const __nsh_hv6 = element("text");
													prop(__nsh_hv6, "style", {
														fontSize: 12,
														color: "#ffffff"
													});
													insert(__nsh_hv6, () => `${part.label}: ${sizeText(part.bytes)}`);
													return __nsh_hv6;
												})());
												prop(__nsh_hv5, "onPress", () => {
													const id = part.id;
													if (!open(id) && part.detail?.length) toggle(id);
												});
												return __nsh_hv5;
											})()));
											return __nsh_hv4;
										})(),
										(() => {
											const __nsh_hv7 = element("view");
											insert(__nsh_hv7, () => parts().map((part) => (() => {
												const __nsh_hv8 = element("view");
												bindProp(__nsh_hv8, "key", () => part.id);
												const __nsh_hv9 = element("view");
												prop(__nsh_hv9, "class", "flex-row items-center");
												prop(__nsh_hv9, "style", {
													gap: 10,
													paddingVertical: 9,
													borderRadius: 8,
													paddingHorizontal: 6
												});
												prop(__nsh_hv9, "hoverStyle", { backgroundColor: "rgba(255,255,255,0.05)" });
												prop(__nsh_hv9, "onPress", () => {
													if (part.detail?.length) toggle(part.id);
												});
												const __nsh_hv10 = element("view");
												bindProp(__nsh_hv10, "style", () => ({
													width: 16,
													height: 16,
													borderRadius: 8,
													backgroundColor: partColor(part.id)
												}));
												const __nsh_hv11 = element("view");
												prop(__nsh_hv11, "style", {
													flexGrow: 1,
													flexShrink: 1,
													minWidth: 0
												});
												const __nsh_hv12 = element("text");
												bindProp(__nsh_hv12, "style", () => ({
													fontSize: 13,
													lineHeight: 18,
													color: props.colors.foreground
												}));
												insert(__nsh_hv12, () => part.label);
												append(__nsh_hv11, __nsh_hv12);
												insert(__nsh_hv11, () => part.description ? (() => {
													const __nsh_hv13 = element("text");
													bindProp(__nsh_hv13, "style", () => ({
														fontSize: 11.5,
														lineHeight: 15,
														color: props.colors.muted
													}));
													insert(__nsh_hv13, () => part.description);
													return __nsh_hv13;
												})() : null);
												const __nsh_hv14 = element("text");
												prop(__nsh_hv14, "class", "font-mono");
												bindProp(__nsh_hv14, "style", () => ({
													fontSize: 12.5,
													color: props.colors.muted
												}));
												insert(__nsh_hv14, () => sizeText(part.bytes));
												append(__nsh_hv9, __nsh_hv10);
												append(__nsh_hv9, __nsh_hv11);
												append(__nsh_hv9, __nsh_hv14);
												insert(__nsh_hv9, () => part.cleanable ? component(PillButton, {
													get colors() {
														return props.colors;
													},
													tone: "danger",
													label: "Очистить",
													onPress: () => pendingClean.set(part.id)
												}) : null);
												append(__nsh_hv8, __nsh_hv9);
												insert(__nsh_hv8, () => open(part.id) && part.detail?.length ? (() => {
													const __nsh_hv15 = element("view");
													prop(__nsh_hv15, "style", {
														paddingLeft: 32,
														paddingBottom: 8
													});
													insert(__nsh_hv15, () => part.detail.map((item, index) => (() => {
														const __nsh_hv16 = element("view");
														bindProp(__nsh_hv16, "key", () => `${part.id}-${item.id}-${index}`);
														prop(__nsh_hv16, "class", "flex-row items-center");
														prop(__nsh_hv16, "style", {
															gap: 10,
															paddingVertical: 4
														});
														const __nsh_hv17 = element("view");
														prop(__nsh_hv17, "style", {
															flexGrow: 1,
															flexShrink: 1,
															minWidth: 0
														});
														const __nsh_hv18 = element("text");
														bindProp(__nsh_hv18, "style", () => ({
															fontSize: 12,
															lineHeight: 16,
															color: props.colors.muted
														}));
														insert(__nsh_hv18, () => item.label || item.id);
														append(__nsh_hv17, __nsh_hv18);
														insert(__nsh_hv17, () => item.description ? (() => {
															const __nsh_hv19 = element("text");
															bindProp(__nsh_hv19, "style", () => ({
																fontSize: 11,
																lineHeight: 14,
																color: props.colors.muted,
																opacity: .8
															}));
															insert(__nsh_hv19, () => item.description);
															return __nsh_hv19;
														})() : null);
														const __nsh_hv20 = element("text");
														prop(__nsh_hv20, "class", "font-mono");
														bindProp(__nsh_hv20, "style", () => ({
															fontSize: 12,
															color: props.colors.muted
														}));
														insert(__nsh_hv20, () => sizeText(item.bytes));
														append(__nsh_hv16, __nsh_hv17);
														append(__nsh_hv16, __nsh_hv20);
														return __nsh_hv16;
													})()));
													return __nsh_hv15;
												})() : null);
												return __nsh_hv8;
											})()));
											return __nsh_hv7;
										})()
									];
								}
							}),
							(() => {
								const __nsh_hv21 = element("view");
								insert(__nsh_hv21, [component(SectionLabel, {
									get colors() {
										return props.colors;
									},
									get children() {
										return "Данные";
									}
								}), component(Card, {
									get colors() {
										return props.colors;
									},
									get children() {
										return (() => {
											const __nsh_hv22 = element("view");
											prop(__nsh_hv22, "style", {
												paddingVertical: 10,
												gap: 2
											});
											const __nsh_hv23 = element("text");
											bindProp(__nsh_hv23, "style", () => ({
												fontSize: 13,
												lineHeight: 18,
												color: props.colors.foreground
											}));
											const __nsh_hv24 = text("Папка данных");
											append(__nsh_hv23, __nsh_hv24);
											const __nsh_hv25 = element("text");
											bindProp(__nsh_hv25, "style", () => ({
												fontSize: 11.5,
												lineHeight: 16,
												color: props.colors.muted
											}));
											insert(__nsh_hv25, () => state().storage.dataDir);
											append(__nsh_hv22, __nsh_hv23);
											append(__nsh_hv22, __nsh_hv25);
											return __nsh_hv22;
										})();
									}
								})]);
								return __nsh_hv21;
							})(),
							(() => {
								const __nsh_hv26 = element("view");
								insert(__nsh_hv26, [component(SectionLabel, {
									get colors() {
										return props.colors;
									},
									get children() {
										return "Резервные копии";
									}
								}), component(Card, {
									get colors() {
										return props.colors;
									},
									get children() {
										return [
											() => state().backups.length ? state().backups.map((backup, index, list) => component(CardRow, {
												get key() {
													return backup.id;
												},
												get colors() {
													return props.colors;
												},
												get title() {
													return backup.id;
												},
												get subtitle() {
													return [stamp(backup.modified), backup.size].filter(Boolean).join(" · ");
												},
												get last() {
													return index === list.length - 1;
												},
												get right() {
													return component(PillButton, {
														get colors() {
															return props.colors;
														},
														tone: "danger",
														label: "Восстановить",
														onPress: () => props.onCommand("backups.restore", { id: backup.id })
													});
												}
											})) : component(CardRow, {
												get colors() {
													return props.colors;
												},
												title: "Копий нет",
												subtitle: "Engine ещё не сделал ни одной",
												last: true
											}),
											component(CardRow, {
												get colors() {
													return props.colors;
												},
												title: "Сделать копию сейчас",
												subtitle: "Снимок базы рядом с данными Engine",
												last: false,
												get right() {
													return component(PillButton, {
														get colors() {
															return props.colors;
														},
														tone: "accent",
														label: "Создать",
														onPress: () => props.onCommand("backups.create")
													});
												}
											}),
											component(CardRow, {
												get colors() {
													return props.colors;
												},
												title: "Хранить копий",
												subtitle: "Старые снимки удаляются автоматически после каждого нового",
												last: true,
												get right() {
													return (() => {
														const __nsh_hv27 = element("view");
														prop(__nsh_hv27, "class", "flex-row items-center");
														prop(__nsh_hv27, "style", { gap: 6 });
														const __nsh_hv28 = element("text");
														prop(__nsh_hv28, "class", "font-mono");
														bindProp(__nsh_hv28, "style", () => ({
															fontSize: 13,
															color: props.colors.foreground
														}));
														insert(__nsh_hv28, () => String(state().settings.backupRetentionCount));
														append(__nsh_hv27, __nsh_hv28);
														insert(__nsh_hv27, component(PillButton, {
															get colors() {
																return props.colors;
															},
															label: "−",
															onPress: () => props.onCommand("settings.backupRetention", { value: Math.max(1, state().settings.backupRetentionCount - 1) })
														}), __nsh_hv28);
														insert(__nsh_hv27, component(PillButton, {
															get colors() {
																return props.colors;
															},
															label: "+",
															onPress: () => props.onCommand("settings.backupRetention", { value: Math.min(100, state().settings.backupRetentionCount + 1) })
														}));
														return __nsh_hv27;
													})();
												}
											})
										];
									}
								})]);
								return __nsh_hv26;
							})()
						];
					}
				}),
				() => pendingClean() ? component(Modal, {
					get title() {
						return `Очистить «${parts().find((part) => part.id === pendingClean())?.label ?? pendingClean()}»?`;
					},
					get colors() {
						return props.colors;
					},
					onDismiss: () => pendingClean.set(null),
					get footer() {
						return [component(Cancel, {
							get colors() {
								return props.colors;
							},
							onPress: () => pendingClean.set(null)
						}), component(Confirm, {
							get colors() {
								return props.colors;
							},
							label: "Очистить",
							onPress: () => {
								const id = pendingClean();
								pendingClean.set(null);
								if (id) props.onCommand("storage.clean", { id });
							}
						})];
					},
					get children() {
						return note(props.colors, `Будет удалено: ${sizeText(parts().find((part) => part.id === pendingClean())?.bytes ?? 0)}. Действие необратимо — данные категории исчезнут, восстановить их будет нельзя.`);
					}
				}) : null
			];
		}
	});
}

//#endregion
//#region pages/network.tsx
function DevicesPage(props) {
	const state = () => props.state();
	const peers = () => state().sync.peers;
	return component(Page, {
		get colors() {
			return props.colors;
		},
		title: "Девайсы",
		hint: "Другие компьютеры, подключённые к этому Mundus",
		get children() {
			return [
				(() => {
					const __nsh_hv0 = element("view");
					insert(__nsh_hv0, [component(SectionLabel, {
						get colors() {
							return props.colors;
						},
						get children() {
							return "Этот компьютер";
						}
					}), component(Card, {
						get colors() {
							return props.colors;
						},
						get children() {
							return component(CardRow, {
								get colors() {
									return props.colors;
								},
								icon: "monitor",
								get iconFill() {
									return props.colors.raised;
								},
								get accent() {
									return props.colors.accent;
								},
								get title() {
									return state().client.name;
								},
								get subtitle() {
									return state().sync.running ? "Текущее устройство · синхронизация включена" : "Текущее устройство";
								},
								get right() {
									return component(StatusDot, {
										get colors() {
											return props.colors;
										},
										get tone() {
											return state().sync.running ? "success" : "muted";
										}
									});
								},
								last: true
							});
						}
					})]);
					return __nsh_hv0;
				})(),
				(() => {
					const __nsh_hv1 = element("view");
					insert(__nsh_hv1, [component(SectionLabel, {
						get colors() {
							return props.colors;
						},
						get children() {
							return "Связанные";
						}
					}), component(Card, {
						get colors() {
							return props.colors;
						},
						get children() {
							return peers().length ? peers().map((device, index, list) => component(CardRow, {
								get key() {
									return device.id;
								},
								get colors() {
									return props.colors;
								},
								icon: "monitor",
								get iconFill() {
									return props.colors.raised;
								},
								get title() {
									return device.name;
								},
								get subtitle() {
									return device.status === "online" ? "Онлайн" : "Не в сети";
								},
								get last() {
									return index === list.length - 1;
								},
								get right() {
									return (() => {
										const __nsh_hv2 = element("view");
										prop(__nsh_hv2, "class", "flex-row items-center gap-2");
										insert(__nsh_hv2, [component(StatusDot, {
											get colors() {
												return props.colors;
											},
											get tone() {
												return device.status === "online" ? "success" : "muted";
											}
										}), component(PillButton, {
											get colors() {
												return props.colors;
											},
											tone: "danger",
											label: "Отключить",
											onPress: () => props.onCommand("device.unlink", { id: device.id })
										})]);
										return __nsh_hv2;
									})();
								}
							})) : component(CardRow, {
								get colors() {
									return props.colors;
								},
								title: "Пока никого",
								subtitle: "Подключите второе устройство, чтобы делиться задачами и заметками",
								last: true
							});
						}
					})]);
					return __nsh_hv1;
				})(),
				(() => {
					const __nsh_hv3 = element("view");
					insert(__nsh_hv3, component(Card, {
						get colors() {
							return props.colors;
						},
						get children() {
							return component(CardRow, {
								get colors() {
									return props.colors;
								},
								icon: "plus",
								get iconFill() {
									return props.colors.raised;
								},
								title: "Подключить устройство",
								subtitle: "Введите код, который показывает другое устройство",
								last: true,
								get right() {
									return component(PillButton, {
										get colors() {
											return props.colors;
										},
										tone: "accent",
										label: "Подключить",
										onPress: () => props.onCommand("connect.open")
									});
								}
							});
						}
					}));
					return __nsh_hv3;
				})()
			];
		}
	});
}
/**
* Where Mundus gets what it knows. The one source this Engine answers for is
* the activity it records on this machine; it has no operation for an outside
* service, so the page names no service and offers no switch that would write
* nowhere — it says what is there and links to it.
*/
function SourcesPage(props) {
	return component(Page, {
		get colors() {
			return props.colors;
		},
		title: "Источники",
		hint: "Откуда Mundus берёт данные на этом компьютере",
		get children() {
			return [(() => {
				const __nsh_hv4 = element("view");
				insert(__nsh_hv4, [component(SectionLabel, {
					get colors() {
						return props.colors;
					},
					get children() {
						return "На этом компьютере";
					}
				}), component(Card, {
					get colors() {
						return props.colors;
					},
					get children() {
						return component(CardRow, {
							get colors() {
								return props.colors;
							},
							icon: "pulse",
							get iconFill() {
								return props.colors.raised;
							},
							get accent() {
								return props.colors.accent;
							},
							title: "Активность",
							subtitle: "Время работы в приложениях",
							last: true,
							get right() {
								return component(PillButton, {
									get colors() {
										return props.colors;
									},
									label: "Открыть",
									onPress: () => props.onCommand("route", { route: "activity" })
								});
							}
						});
					}
				})]);
				return __nsh_hv4;
			})(), (() => {
				const __nsh_hv5 = element("view");
				insert(__nsh_hv5, [component(SectionLabel, {
					get colors() {
						return props.colors;
					},
					get children() {
						return "Внешние сервисы";
					}
				}), component(Card, {
					get colors() {
						return props.colors;
					},
					get children() {
						return component(CardRow, {
							get colors() {
								return props.colors;
							},
							icon: "globe",
							get iconFill() {
								return props.colors.raised;
							},
							get accent() {
								return props.colors.muted;
							},
							title: "Hevy",
							subtitle: "Тренировки из CSV · just hevy-import --csv <файл>",
							last: true
						});
					}
				})]);
				return __nsh_hv5;
			})()];
		}
	});
}

//#endregion
//#region App.tsx
const state = signal(globalThis.__MUNDUS_MANAGER_INITIAL__ ?? demoState);
const search = signal("");
const confirmStop = signal(false);
const confirmInstall = signal(false);
const restoreId = signal("");
const connectOpen = signal(false);
const connectCode = signal("");
const Bridge = nativeComponent("manager.bridge", {
	props: ["route"],
	events: [
		"state",
		"navigate",
		"activity"
	]
});
let session;
/** The palette the pages wear. Mundus keeps one: themes belong to the apps the
* person runs inside it, not to the Manager's own window. */
const colors = () => cobaltFoundry;
function patch(next) {
	state.set({
		...state(),
		...next
	});
}
/** Sends an Engine operation. Without a host the call goes nowhere, and the
* pages keep their demo values so the interface still reads in `nsh dev`. */
function dispatch(name, args = {}) {
	try {
		session?.command(name, args);
	} catch {}
}
/**
* What a press means. Irreversible Engine operations ask first, and everything
* else is a plain call.
*/
function command(name, args = {}) {
	switch (name) {
		case "server.stop":
			confirmStop.set(true);
			return;
		case "updates.install":
			confirmInstall.set(true);
			return;
		case "backups.restore":
			restoreId.set(String(args.id ?? ""));
			return;
		case "connect.open":
			connectOpen.set(true);
			return;
		case "report.open":
			openReport(args.kind === "feature" ? "feature" : "bug");
			dispatch("report.dismiss");
			return;
		case "pairing.hide":
			patch({ sync: {
				...state().sync,
				ownCode: ""
			} });
			return;
		case "settings.autostart":
			patch({ settings: {
				...state().settings,
				autostart: Boolean(args.value)
			} });
			dispatch(name, args);
			return;
		case "settings.telemetry":
			patch({ settings: {
				...state().settings,
				telemetry: Boolean(args.value)
			} });
			dispatch(name, args);
			return;
		case "settings.autoCrashReport":
			patch({ settings: {
				...state().settings,
				autoCrashReport: Boolean(args.value)
			} });
			dispatch(name, args);
			return;
		case "settings.updateChannel":
			patch({ settings: {
				...state().settings,
				updateChannel: args.value ? "nightly" : "stable"
			} });
			dispatch(name, args);
			return;
		case "route":
			go(String(args.route));
			return;
		default: dispatch(name, args);
	}
}
/**
* A window with no system bar of its own: the first row of the content is the
* band the caption buttons sit in, and `titleBar()` reports the caption area so
* the sidebar can inset below it.
*/
function useHiddenChrome() {
	effect(() => currentWindow().set({ titleBar: {
		style: "hidden",
		height: 48
	} }));
}
function renderPage(page) {
	const props = {
		colors: colors(),
		state: () => state(),
		onCommand: command
	};
	switch (page) {
		case "sources": return component(SourcesPage, props);
		case "storage": return component(StoragePage, props);
		case "activity": return component(ActivityPage, props);
		case "devices": return component(DevicesPage, props);
		case "settings": return component(PreferencesPage, props);
		default: return component(ServerPage, props);
	}
}
/**
* The sidebar: the product's own groups, and nothing built from data — every
* row is a page the Manager was built around.
*/
function sidebarGroups() {
	const status = state().engine.status;
	const caption = status === "running" ? "Работает" : status === "starting" ? "Запускается" : status === "stopping" ? "Останавливается" : "Не отвечает";
	return navigation.map((group) => ({
		...group,
		entries: group.entries.map((entry) => entry.route === "server" ? {
			...entry,
			caption
		} : entry)
	}));
}
/**
* The pairing request the Engine is holding, if there is one to answer. The
* Engine is the one that closes the handshake: the modal leaves only once the
* poller reports the request gone, so a failed call keeps it on screen.
*/
function pendingPairing() {
	return state().sync.incoming[0];
}
function PairingModal(props) {
	const request = pendingPairing();
	if (!request) return null;
	const answer = (name) => dispatch(name, { id: request.id });
	const who = request.platform && request.appVersion ? `${request.platform} · ${request.appVersion}` : void 0;
	return component(Modal, {
		title: "Запрос на подключение",
		get colors() {
			return props.colors;
		},
		onDismiss: () => answer("sync.decline"),
		get footer() {
			return [component(Cancel, {
				get colors() {
					return props.colors;
				},
				label: "Отклонить",
				onPress: () => answer("sync.decline")
			}), component(Confirm, {
				get colors() {
					return props.colors;
				},
				label: "Принять",
				onPress: () => answer("sync.accept")
			})];
		},
		get children() {
			return [
				(() => {
					const __nsh_hv0 = element("text");
					bindProp(__nsh_hv0, "style", () => ({
						fontSize: 13,
						lineHeight: 19,
						color: props.colors.foreground
					}));
					insert(__nsh_hv0, () => `«${request.name}» хочет подключиться к этому компьютеру.`);
					return __nsh_hv0;
				})(),
				() => who ? note(props.colors, who) : null,
				() => note(props.colors, "Устройство получит доступ к задачам, заметкам и истории. Подключайте только то, что узнаёте.")
			];
		}
	});
}
function App() {
	useHiddenChrome();
	return (() => {
		const __nsh_hv1 = element("view");
		prop(__nsh_hv1, "class", "h-full w-full");
		bindProp(__nsh_hv1, "style", () => ({ backgroundColor: colors().shell }));
		const __nsh_hv2 = element("view");
		prop(__nsh_hv2, "class", "min-h-0 flex-1 flex-row");
		const __nsh_hv3 = element("view");
		prop(__nsh_hv3, "class", "h-full relative overflow-hidden");
		bindProp(__nsh_hv3, "style", () => ({
			width: settingsMetrics.sidebarWidth,
			backgroundColor: colors().shell
		}));
		spread(__nsh_hv3, dragBinding());
		const __nsh_hv4 = element("view");
		prop(__nsh_hv4, "class", "absolute inset-0");
		spread(__nsh_hv4, dragBinding());
		append(__nsh_hv3, __nsh_hv4);
		insert(__nsh_hv3, component(Sidebar, {
			get colors() {
				return colors();
			},
			get groups() {
				return sidebarGroups();
			},
			get current() {
				return currentRoute();
			},
			get search() {
				return search();
			},
			get updates() {
				return state().updates;
			},
			get topInset() {
				return sidebarTopInset(settingsMetrics.searchHeight);
			},
			onSearch: (value) => search.set(value),
			onNavigate: (next) => go(next),
			onCommand: command
		}));
		const __nsh_hv5 = element("view");
		prop(__nsh_hv5, "class", "relative min-h-0 min-w-0 flex-1");
		insert(__nsh_hv5, [component(Sheet, {
			get colors() {
				return colors();
			},
			get children() {
				return renderPage(currentRoute());
			}
		}), component(PageBar, {})]);
		append(__nsh_hv2, __nsh_hv3);
		append(__nsh_hv2, __nsh_hv5);
		append(__nsh_hv1, __nsh_hv2);
		insert(__nsh_hv1, component(Bridge, {
			ref: (node) => {
				session = { command: (name, args) => node.command(name, args) };
				connectHost((name) => node.command(name, {}));
			},
			get route() {
				return currentRoute();
			},
			onState: (next) => {
				const before = state().engine.status;
				state.set(next);
				if (before !== "running" && next.engine.status === "running") dispatch("route.reload");
			},
			onNavigate: (event) => go(event.route),
			onActivity: (event) => activityDetail.set(event)
		}), __nsh_hv2);
		insert(__nsh_hv1, [
			component(PairingModal, { get colors() {
				return colors();
			} }),
			component(ReportDialog, {
				get colors() {
					return colors();
				},
				get report() {
					return state().report ?? null;
				},
				onCommand: command
			}),
			() => confirmStop() ? component(Modal, {
				title: "Остановить Mundus?",
				get colors() {
					return colors();
				},
				onDismiss: () => confirmStop.set(false),
				get footer() {
					return [component(Cancel, {
						get colors() {
							return colors();
						},
						onPress: () => confirmStop.set(false)
					}), component(Confirm, {
						get colors() {
							return colors();
						},
						tone: "danger",
						label: "Остановить",
						onPress: () => {
							confirmStop.set(false);
							dispatch("server.stop");
						}
					})];
				},
				get children() {
					return note(colors(), "Atlas потеряет связь с этим компьютером до следующего запуска. Данные останутся на месте.");
				}
			}) : null,
			() => confirmInstall() ? component(Modal, {
				title: "Установить обновление?",
				get colors() {
					return colors();
				},
				onDismiss: () => confirmInstall.set(false),
				get footer() {
					return [component(Cancel, {
						get colors() {
							return colors();
						},
						onPress: () => confirmInstall.set(false)
					}), component(Confirm, {
						get colors() {
							return colors();
						},
						label: "Установить",
						onPress: () => {
							confirmInstall.set(false);
							dispatch("updates.install");
						}
					})];
				},
				get children() {
					return note(colors(), "Mundus закроется, поставит новую версию и запустится снова. Это займёт около минуты.");
				}
			}) : null,
			() => restoreId() ? component(Modal, {
				title: "Восстановить копию?",
				get colors() {
					return colors();
				},
				onDismiss: () => restoreId.set(""),
				get footer() {
					return [component(Cancel, {
						get colors() {
							return colors();
						},
						onPress: () => restoreId.set("")
					}), component(Confirm, {
						get colors() {
							return colors();
						},
						tone: "danger",
						label: "Восстановить",
						onPress: () => {
							const id = restoreId();
							restoreId.set("");
							dispatch("backups.restore", { id });
						}
					})];
				},
				get children() {
					return note(colors(), `База заменится копией ${restoreId()}. Всё, что записано после неё, пропадёт.`);
				}
			}) : null,
			() => connectOpen() ? component(Modal, {
				title: "Подключить устройство",
				get colors() {
					return colors();
				},
				onDismiss: () => connectOpen.set(false),
				get footer() {
					return [component(Cancel, {
						get colors() {
							return colors();
						},
						onPress: () => connectOpen.set(false)
					}), component(Confirm, {
						get colors() {
							return colors();
						},
						label: "Подключить",
						onPress: () => {
							const code = connectCode();
							connectOpen.set(false);
							connectCode.set("");
							dispatch("connect.code", { value: code });
						}
					})];
				},
				get children() {
					return [() => note(colors(), "Откройте Mundus на другом устройстве, покажите там код и введите его здесь."), component(TextInput, {
						get colors() {
							return colors();
						},
						get value() {
							return connectCode();
						},
						placeholder: "Код подключения",
						accessibilityLabel: "Код подключения",
						onChange: (value) => connectCode.set(value)
					})];
				}
			}) : null
		]);
		return __nsh_hv1;
	})();
}
mount(App);

//#endregion