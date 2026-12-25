<%@ Page Title="HTML server controls" Language="C#" MasterPageFile="~/Site.Master" AutoEventWireup="true" CodeBehind="HtmlControls.aspx.cs" Inherits="ClassASPNET.HtmlControlsPage" %>
<asp:Content ID="Body" ContentPlaceHolderID="MainContent" runat="server">
<div class="cols">
    <div class="card">
        <h2><i class="fa-solid fa-i-cursor"></i> Inputs</h2>
        <div class="field"><label for="<%= hText.ClientID %>">Text</label><input id="hText" runat="server" type="text" maxlength="20" value="initial" onserverchange="Any_ServerChange" /></div>
        <div class="field"><label for="<%= hPassword.ClientID %>">Password</label><input id="hPassword" runat="server" type="password" /></div>
        <div class="field"><label for="<%= hEmail.ClientID %>">Email</label><input id="hEmail" runat="server" type="email" /></div>
        <div class="field"><label for="<%= hArea.ClientID %>">Text area</label><textarea id="hArea" runat="server" rows="3" cols="30" onserverchange="Any_ServerChange">Area text</textarea></div>
        <div class="field"><label for="<%= hSelect.ClientID %>">Select</label><select id="hSelect" runat="server" onserverchange="Any_ServerChange"><option value="a">Alpha</option><option value="b" selected="selected">Beta</option><option>Gamma</option></select></div>
        <p><input id="hCheck" runat="server" type="checkbox" checked="true" onserverchange="Any_ServerChange" /> Check
           <input id="hRadioA" runat="server" type="radio" name="grp" value="A" checked="true" /> A <input id="hRadioB" runat="server" type="radio" name="grp" value="B" /> B</p>
        <input id="hHidden" runat="server" type="hidden" value="secret" /><input id="hFile" runat="server" type="file" />
        <div class="row">
            <input id="hSubmit" runat="server" type="submit" value="Submit input" onserverclick="hSubmit_ServerClick" />
            <input id="hButton" runat="server" type="button" value="Button input" onserverclick="Any_ServerClick" />
            <input id="hReset" runat="server" type="reset" value="Reset" />
            <button id="hRich" runat="server" type="button" onserverclick="Any_ServerClick"><i class="fa-solid fa-check"></i> Rich button</button>
            <input id="hImage" runat="server" type="image" src="~/Content/img/save.svg" alt="Save" onserverclick="hImage_ServerClick" />
        </div>
    </div>
    <div class="card">
        <h2><i class="fa-solid fa-code"></i> Elements</h2>
        <p><a id="hAnchor" runat="server" href="~/Default.aspx" title="Dashboard">Anchor</a> <a id="hAction" runat="server" onserverclick="Any_ServerClick">Server anchor</a></p>
        <img id="hPicture" runat="server" src="~/Content/img/logo.svg" alt="Logo" />
        <div id="hBox" runat="server" class="box">Generic element</div>
        <table id="hTable" runat="server" class="table" border="0"><tr><td>One</td><td>Two</td></tr></table>
        <span id="hOutput" runat="server" class="result">Nothing submitted.</span>
        <audio id="hAudio" runat="server" src="~/Content/none.mp3"></audio>
        <video id="hVideo" runat="server" src="~/Content/none.mp4" width="160" height="90"><source id="hSource" runat="server" src="~/Content/none.webm" type="video/webm" /><track id="hTrack" runat="server" src="~/Content/none.vtt" kind="captions" /></video>
        <embed id="hEmbed" runat="server" src="~/Content/img/logo.svg" type="image/svg+xml" />
        <map name="hotspots"><area id="hArea2" runat="server" href="~/Default.aspx" shape="rect" coords="0,0,10,10" alt="Corner" /></map>
        <iframe id="hFrame" runat="server" src="about:blank" title="Empty frame" width="200" height="40"></iframe>
    </div>
</div>
</asp:Content>
